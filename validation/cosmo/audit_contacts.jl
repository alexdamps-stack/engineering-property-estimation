# julia --project=validation/julia validation/cosmo/audit_contacts.jl
using Clapeyron, JSON3, LinearAlgebra, Printf

VERSION == v"1.11.7" || error("Julia 1.11.7 is required")
pkgversion(Clapeyron) == v"0.6.30" || error("Clapeyron 0.6.30 is required")

const ROOT = normpath(joinpath(@__DIR__, "../.."))
const SOURCE = joinpath(ROOT, "data/source-extracts")
const PROFILES = joinpath(SOURCE, "cosmo-sac-pyscf-v1")
const CIDS = Dict(
    "benzene" => 241, "n-hexane" => 8058, "sulfolane" => 31347,
    "n-formylmorpholine" => 20417, "furfural" => 7362, "water" => 962,
    "2-methyltetrahydrofuran" => 7301, "cyclopentyl-methyl-ether" => 138539,
)
const P = 101325.0
const R_COSMO = (1.38064903e-23 * 6.022140758e23) / 4184.0
const FIT = JSON3.read(read(joinpath(PROFILES, "params.json"), String))

function profile(id)
    lines = readlines(joinpath(PROFILES, "$(CIDS[id]).sigma"))
    header = JSON3.read(chopprefix(lines[1], "# meta: "))
    areas = [parse(Float64, split(line)[2]) for line in lines[4:end]]
    @assert length(areas) == 153
    (; areas, volume = header["volume [A^3]"],
       epsilon = header["disp. e/kB [K]"], class = header["disp. flag"])
end

function stock_model(ids, profiles)
    param(name, values) = Clapeyron.SingleParam(name, ids, collect(values))
    bins = (1:51, 52:102, 103:153)
    names = ("Pnhb", "POH", "POT")
    vectors = map((name, range) -> param(name, [m.areas[range] for m in profiles]), names, bins)
    params = Clapeyron.COSMOSAC10Param(
        vectors..., param("V", [m.volume for m in profiles]),
        param("A", [sum(m.areas) for m in profiles]),
    )
    pure = Clapeyron.init_puremodel(Clapeyron.BasicIdeal, ids, String[], false)
    Clapeyron.COSMOSAC10(ids, params, pure, 1e-12, String[])
end

# Substitute the symmetric exchange kernel while using Clapeyron's
# combinatorial term, area mixing, and Gauss–Seidel segment iteration.
struct SymmetricCOSMO <: Clapeyron.COSMOSAC10Model
    components::Vector{String}
    params::Clapeyron.COSMOSAC10Param
    absolutetolerance::Float64
    es::NTuple{2, Float64}
    hb::Matrix{Float64}
    r::Float64
end

function SymmetricCOSMO(stock, fit, r)
    hb = [0.0 0.0 0.0; 0.0 fit.c_OH_OH fit.c_OH_OT; 0.0 fit.c_OH_OT fit.c_OT_OT]
    SymmetricCOSMO(stock.components, stock.params, stock.absolutetolerance,
                   (fit.A_ES, fit.B_ES), hb, r)
end

function Clapeyron.PΔW(model::SymmetricCOSMO, p, t, x, probabilities, supported)
    ces = model.es[1] + model.es[2] / t^2
    sigma(i) = (mod(i - 1, 51) - 25) * 0.001
    class(i) = div(i - 1, 51) + 1
    function weight(i, j)
        si, sj = sigma(i), sigma(j)
        hb = si * sj < 0 ? model.hb[class(i), class(j)] : 0.0
        energy = ces * (si + sj)^2 - hb * (si - sj)^2
        probabilities[j] * exp(-energy / (model.r * t))
    end
    [weight(i, j) for i in supported, j in supported]
end

function matched_logs(model, t, x, area)
    Clapeyron.lnγ_comb(model, P, t, x) + (7.5 / area) * Clapeyron.lnγ_res(model, P, t, x)
end

function dispersion_matrix(profiles)
    any(m -> m.epsilon === nothing, profiles) && return nothing
    function coefficient(i, j)
        i == j && return 0.0
        first, second = profiles[i], profiles[j]
        water_acceptor = (first.class == "H2O" && second.class == "HB-ACCEPTOR") ||
                         (second.class == "H2O" && first.class == "HB-ACCEPTOR")
        # These three contact systems contain no carboxylic acids.
        sign = water_acceptor ? -1 : 1
        sign * 0.27027 * (sqrt(first.epsilon) - sqrt(second.epsilon))^2 / 2
    end
    [coefficient(i, j) for i in eachindex(profiles), j in eachindex(profiles)]
end

function levels(ids, t)
    profiles = profile.(ids)
    stock = stock_model(ids, profiles)
    symmetric = SymmetricCOSMO(stock, FIT.hsieh_defaults, 0.001987)
    standard = SymmetricCOSMO(stock, FIT.hsieh_defaults, R_COSMO)
    refit = SymmetricCOSMO(stock, FIT.final_params, R_COSMO)
    terms = dispersion_matrix(profiles)
    models = [
        "stock 0.6.30" => (x -> log.(activity_coefficient(stock, P, t, x))),
        "symmetric OH-OT" => (x -> matched_logs(symmetric, t, x, 7.5)),
        "symmetric, 7.25 Å²" => (x -> matched_logs(standard, t, x, 7.25)),
        "PySCF refit" => (x -> matched_logs(refit, t, x, 7.25)),
    ]
    if terms !== nothing
        push!(models, "PySCF refit + dispersion" => (x -> begin
            partial = terms * x
            matched_logs(refit, t, x, 7.25) + partial .- dot(x, partial) / 2
        end))
    end
    models
end

normalize(x) = x / sum(x)
potentials(lngamma, x) = log.(x) + lngamma(x)

# Solve isoactivity and material conservation from logit extract allocations.
# An experimental initial guess is explicitly used as a solver diagnostic.
function contact(z, measured_allocation, lngamma)
    homogeneous = dot(z, potentials(lngamma, z))
    function state(q)
        ext = z ./ (1 .+ exp.(-q))
        raf = z - ext
        x = normalize(raf)
        y = normalize(ext)
        mu_r = potentials(lngamma, x)
        mu_e = potentials(lngamma, y)
        (; x, y, beta = sum(ext), residual = mu_e - mu_r,
           delta_g = dot(ext, mu_e) + dot(raf, mu_r) - homogeneous)
    end
    candidates = []
    for allocation in (measured_allocation, [0.35, 0.05, 0.9], [0.65, 0.2, 0.8],
                       [0.8, 0.35, 0.95], [0.5, 0.4, 0.6])
        q = log.(allocation ./ (1 .- allocation))
        for _ in 1:45
            s = state(q)
            error = norm(s.residual, Inf)
            if error < 1e-9
                if s.delta_g < -1e-8 && norm(s.x - s.y, Inf) > 1e-5
                    if s.y[3] < s.x[3]
                        s = (; x = s.y, y = s.x, beta = 1 - s.beta,
                             residual = -s.residual, delta_g = s.delta_g)
                    end
                    push!(candidates, s)
                end
                break
            end
            step = 1e-4
            jacobian = hcat([(state(q .+ step .* ((1:3) .== j)).residual - s.residual) / step
                             for j in 1:3]...)
            direction = qr(jacobian, ColumnNorm()) \ s.residual
            all(isfinite, direction) || break
            direction /= max(1, norm(direction, Inf) / 4)
            accepted = false
            for i in 0:12
                trial = clamp.(q - direction / 2^i, -25, 25)
                if norm(state(trial).residual, Inf) < error
                    q = trial
                    accepted = true
                    break
                end
            end
            accepted || break
        end
    end
    isempty(candidates) ? nothing : argmin(s -> s.delta_g, candidates)
end

function input_cases()
    cases = []
    refinery = JSON3.read(read(joinpath(SOURCE, "cosmo-extraction-v1.json"), String))
    for c in refinery.cases
        e = [c.extract_benzene, 1 - c.extract_benzene - c.extract_solvent, c.extract_solvent]
        r = [c.raffinate_benzene, 1 - c.raffinate_benzene - c.raffinate_solvent, c.raffinate_solvent]
        push!(cases, (; ids = ["benzene", "n-hexane", c.solvent], t = c.temperature_k,
                      m = [78.11184, 86.17536, c.solvent_molar_mass_g_mol], e, r))
    end
    furfural = JSON3.read(read(joinpath(SOURCE, "cosmo-furfural-extraction-v1.json"), String))
    for c in furfural.cases
        push!(cases, (; ids = ["furfural", "water", c.solvent], t = c.temperature_k,
                      m = [furfural.solute_molar_mass_g_mol, furfural.water_molar_mass_g_mol,
                           c.solvent_molar_mass_g_mol],
                      e = collect(c.extract_mass_fractions), r = collect(c.raffinate_mass_fractions)))
    end
    cases
end

function common_feed(cases)
    println("\nCommon feed: 298.15 K, 1 kg of 5 wt% aqueous furfural and 1 kg solvent")
    solvents = unique(c.ids[3] for c in cases if c.ids[1] == "furfural")
    for solvent in solvents
        c = first(filter(c -> c.ids[3] == solvent, cases))
        z = normalize([0.025, 0.475, 0.5] ./ c.m)
        println("  ", solvent)
        for (name, lngamma) in levels(c.ids, 298.15)
            split = contact(z, [0.8, 0.03, 0.98], lngamma)
            if split === nothing
                println("    ", name, ": split unresolved")
                continue
            end
            recovery = split.beta * split.y ./ z
            @printf("    %-25s recovery %.3f%%, water to extract %.3f g, solvent to raffinate %.3f g\n",
                    name, 100 * recovery[1], 950 * recovery[2], 1000 * (1 - recovery[3]))
        end
    end
end

function stock_flash_probes(cases)
    println("\nStock Michelsen LLE and Gibbs–Duhem probes")
    for solvent in ("sulfolane", "2-methyltetrahydrofuran", "cyclopentyl-methyl-ether")
        c = first(filter(c -> c.ids[3] == solvent, cases))
        e, r = c.e ./ c.m, c.r ./ c.m
        x, y = normalize(r), normalize(e)
        z = normalize(r + e)
        model = stock_model(c.ids, profile.(c.ids))
        method = Clapeyron.MichelsenTPFlash(equilibrium = :lle, x0 = x, y0 = y)
        flash = Clapeyron.tp_flash2(model, P, c.t, z, method)
        active = count(>(1e-8), flash.fractions)
        println("  ", solvent, " ", c.t, " K, active phases ", active,
                ", phase fractions ", flash.fractions)
        stock(x) = log.(activity_coefficient(model, P, c.t, x))
        if active == 2
            a, b = flash.compositions
            ma, mb = potentials(stock, a), potentials(stock, b)
            isoactivity = norm(ma - mb, Inf)
            # The mixing-Gibbs term x ln(x) has its usual zero limit.
            mixing_g(x, mu) = sum(x[i] * mu[i] for i in eachindex(x) if x[i] > 0)
            delta_g = flash.fractions[1] * mixing_g(a, ma) +
                      flash.fractions[2] * mixing_g(b, mb) - dot(z, potentials(stock, z))
            @printf("    stock split max |Δln(activity)| %.5g, ΔG/RT %.5g\n", isoactivity, delta_g)
            println("    components at zero composition: ", c.ids[iszero.(a)], " / ", c.ids[iszero.(b)])
        end
        h = 1e-6
        displacement = [h, -h, 0.0]
        for (name, f) in levels(c.ids, c.t)[[1, 4]]
            residual = dot(z, (f(z + displacement) - f(z - displacement)) / (2h))
            @printf("    %s Gibbs–Duhem directional residual %+.5g\n", name, residual)
        end
    end
end

function audit()
    fixture = JSON3.read(read(joinpath(ROOT, "validation/fixtures/cosmo-sac-pyscf-v1.json"), String))
    max_difference = 0.0
    checked = 0
    cases = input_cases()
    for c in cases
        e, r = c.e ./ c.m, c.r ./ c.m
        z = normalize(e + r)
        allocation = e ./ (e + r)
        x, y = normalize(r), normalize(e)
        observed_selectivity = (y[1] / x[1]) / (y[2] / x[2])
        @printf("\n%s %.2f K observed recovery %.3f%%, carryover %.3f%%, selectivity %.3f\n",
                c.ids[3], c.t, 100 * allocation[1], 100 * allocation[2], observed_selectivity)
        for (name, lngamma) in levels(c.ids, c.t)
            mismatch = potentials(lngamma, y) - potentials(lngamma, x)
            split = contact(z, allocation, lngamma)
            @printf("  %-26s measured endpoint Δln(activity) [%+.4f, %+.4f, %+.4f]",
                    name, mismatch...)
            if split === nothing
                println("  split unresolved")
                continue
            end
            recovery = split.beta * split.y ./ z
            selectivity = (split.y[1] / split.x[1]) / (split.y[2] / split.x[2])
            @printf("  recovery %.3f%% carryover %.3f%% selectivity %.3f ΔG/RT %.6g\n",
                    100 * recovery[1], 100 * recovery[2], selectivity, split.delta_g)
            if startswith(name, "PySCF refit")
                dsp = endswith(name, "dispersion")
                original = only(filter(f -> f.ids == c.ids && f.temperature_k == c.t &&
                                             f.dsp == dsp && norm(f.z - z, Inf) < 1e-12,
                                       fixture.contact))
                if original.split !== nothing
                    err = maximum((norm(split.x - original.split.raffinate, Inf),
                                   norm(split.y - original.split.extract, Inf),
                                   abs(split.beta - original.split.extract_mole_fraction)))
                    max_difference = max(max_difference, err)
                    checked += 1
                    @assert err <= fixture.tolerances.contact_mole_fraction
                end
            end
        end
    end
    @assert checked == count(c -> c.split !== nothing, fixture.contact)
    @printf("\nMatched Clapeyron vs independent cCOSMO/SciPy fixture: %d splits, max absolute difference %.3g\n",
            checked, max_difference)
    common_feed(cases)
    stock_flash_probes(cases)
end

if abspath(PROGRAM_FILE) == @__FILE__
    audit()
end
