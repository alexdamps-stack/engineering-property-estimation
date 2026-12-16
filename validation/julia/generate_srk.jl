# Independent SRK-1972 fixture. Inputs contain no engine outputs.
include("generate.jl")

const INPUT = joinpath(ROOT, "validation/srk-inputs.json")
const SRK_OA = (9 * (cbrt(2.0) - 1))^-1
const SRK_OB = (cbrt(2.0) - 1) / 3

function matched_srk(ids, kij)
    records = [DATA[String(id)] for id in ids]
    coeffs = [Float64.(c.ideal_gas.coefficients[1][1:5]) .* R for c in records]
    constants = [c.constants for c in records]
    mw = [Float64(c.molar_mass_kg_per_mol) * 1000 for c in constants]
    ideal = ReidIdeal(String.(ids); userlocations=(;
        a=getindex.(coeffs, 1), b=getindex.(coeffs, 2), c=getindex.(coeffs, 3),
        d=getindex.(coeffs, 4), e=getindex.(coeffs, 5), Mw=mw))
    params = (; Tc=[Float64(c.critical_temperature_K) for c in constants],
        Pc=[Float64(c.critical_pressure_Pa) for c in constants], Mw=mw,
        acentricfactor=[Float64(c.acentric_factor) for c in constants],
        k=hcat([Float64.(row) for row in kij]...), l=zeros(length(ids), length(ids)))
    model = SRK(String.(ids); idealmodel=ideal, alpha=SoaveAlpha, translation=NoTranslation,
        mixing=vdW1fRule, userlocations=params,
        reference_state=ReferenceState(:ideal_gas; T0=298.15, P0=100000.0, H0=0.0, S0=0.0))
    @assert Clapeyron.Rgas(model) == R
    @assert Clapeyron.α_m(model, model.alpha) == (0.480, 1.574, -0.176)
    for i in eachindex(ids), j in eachindex(ids)
        tc, pc = params.Tc[i], params.Pc[i]
        a_i = SRK_OA * (R * tc)^2 / pc
        a_j = SRK_OA * (R * params.Tc[j])^2 / params.Pc[j]
        b_i = SRK_OB * R * tc / pc
        b_j = SRK_OB * R * params.Tc[j] / params.Pc[j]
        @assert isapprox(model.params.a.values[i,j], sqrt(a_i * a_j) * (1 - params.k[i,j]); rtol=5e-14)
        @assert isapprox(model.params.b.values[i,j], (b_i + b_j) / 2; rtol=5e-14)
    end
    for pure in split_model(Clapeyron.idealmodel(model))
        @assert abs(enthalpy(pure, 100000.0, 298.15)) < 1e-8
        @assert abs(entropy(pure, 100000.0, 298.15)) < 1e-8
    end
    model
end

function srk_model(case)
    matched_srk(case.ids, case.kij)
end

function srk_homogeneous(case)
    state = phase_properties(srk_model(case), case.p, case.T, Float64.(case.x), Symbol(case.root))
    merge(Dict(case), Dict("variant" => "SRK", "state" => state))
end

function srk_phase(model, p, t, x, fraction, root)
    Dict("fraction" => fraction, "composition" => x, "state" => phase_properties(model, p, t, x, root))
end

function inverse_targets(phases)
    Dict(key => sum(ph["fraction"] * ph["state"][key] for ph in phases) for key in ("h", "s"))
end

function srk_tp(case)
    model = srk_model(case)
    p, t, z = case.p, case.T, Float64.(case.z)
    flash = Clapeyron.tp_flash2(model, p, t, z, MultiPhaseTPFlash(; max_phases=2, K_tol=1e-12))
    @assert length(flash.fractions) == case.phase_count case.id
    order = sortperm(flash.volumes; rev=true)
    phases = [
        srk_phase(model, p, t, flash.compositions[i], flash.fractions[i],
            case.phase_count == 1 ? Symbol(case.inverse_root) : n == 1 ? :vapour : :liquid)
        for (n, i) in enumerate(order)
    ]
    @assert maximum(abs, sum(ph["fraction"] * ph["composition"] for ph in phases) - z) < 1e-10
    if length(phases) == 2
        vapor, liquid = phases
        @assert vapor["state"]["molar_volume"] > 1.5 * liquid["state"]["molar_volume"]
        logf(ph) = log.(ph["composition"]) + ph["state"]["ln_phi"]
        @assert maximum(abs, logf(vapor) - logf(liquid)) < 1e-9 case.id
    end
    merge(Dict(case), Dict("variant" => "SRK", "phases" => phases, "targets" => inverse_targets(phases)))
end

function srk_saturation(case)
    kij = [[0.0]]
    model = matched_srk(case.ids, kij)
    t, z, beta = case.T, [1.0], case.vapor_fraction
    p, _, _ = saturation_pressure(model, t)
    phases = [srk_phase(model, p, t, z, beta, :vapour),
              srk_phase(model, p, t, z, 1 - beta, :liquid)]
    @assert abs(only(phases[1]["state"]["ln_phi"]) - only(phases[2]["state"]["ln_phi"])) < 1e-9
    merge(Dict(case), Dict("variant" => "SRK", "p" => p, "z" => z, "kij" => kij,
        "phases" => phases, "targets" => inverse_targets(phases)))
end

function generate_srk(output_path)
    @assert VERSION == v"1.11.7" && pkgversion(Clapeyron) == v"0.6.30"
    inputs = JSON3.read(read(INPUT, String))
    # A3/A5 homogeneous and inverse budgets, plus A13's saturation pressure budget.
    tolerances = Dict("temperature"=>[2e-6,0.0], "pressure"=>[0.02,2e-8],
        "fraction"=>[2e-8,0.0], "composition"=>[2e-8,1e-7], "Z"=>[2e-10,2e-9],
        "mass_density"=>[1e-7,2e-9], "molar_volume"=>[1e-12,2e-9],
        "h"=>[2e-5,2e-9], "s"=>[2e-7,2e-9], "h_res"=>[2e-5,2e-9], "s_res"=>[2e-7,2e-9],
        "cp"=>[2e-5,2e-8], "cv"=>[2e-5,2e-8], "sound"=>[2e-4,2e-8], "ln_phi"=>[2e-9,2e-9])
    output = Dict("schema"=>"srk-clapeyron-reference-v1", "julia_version"=>string(VERSION),
        "clapeyron_version"=>string(pkgversion(Clapeyron)),
        "clapeyron_commit"=>"3440a15ba224664cac5b24441ac8adacbaf326f9",
        "input_sha256"=>Dict(replace(relpath(p,ROOT),'\\'=>'/')=>bytes2hex(sha256(read(p)))
            for p in (SOURCE, INPUT, joinpath(@__DIR__,"generate.jl"))),
        "generator_sha256"=>bytes2hex(sha256(read(@__FILE__))),
        "manifest_sha256"=>bytes2hex(sha256(read(joinpath(@__DIR__,"Manifest.toml")))),
        "formulation"=>"Exact SRK factors, SoaveAlpha, vdW1fRule with explicit kij and l=0, NoTranslation, shared R and NASA7/ReidIdeal; pure ideal h=s=0 at 298.15 K and 1 bar",
        "tolerances"=>tolerances, "homogeneous"=>srk_homogeneous.(inputs.homogeneous),
        "tp"=>srk_tp.(inputs.tp), "pure_saturation"=>srk_saturation.(inputs.pure_saturation))
    @assert finite_tree(output)
    open(output_path, "w") do io
        JSON3.pretty(io, output)
        println(io)
    end
end

if abspath(PROGRAM_FILE) == @__FILE__
    length(ARGS) == 2 && ARGS[1] == "--output" || error("usage: generate_srk.jl --output candidate.json")
    generate_srk(ARGS[2])
end
