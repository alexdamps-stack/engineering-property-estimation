# Independent water/petroleum-cut condenser qualification case (#190).
# Julia 1.11.7 in the locked environment. Does not run or read the Rust code.
include("generate_vlle.jl")

const CUT_SOURCE = joinpath(ROOT, "validation/fixtures/pseudo-components-v1.json")
const CUT = only(s for s in JSON3.read(read(CUT_SOURCE, String)).species
                 if s.id == "pseudo:surrogate-n-decane")
const CONDENSER_T = 298.15
const PRESSURE = 101325.0
const INLET_T = 500.0
const KIJ = 0.5 # Explicit approximation used in the steam fractionator fixture.
const WET_FEED = [0.1, 0.9] # water, n-decane cut

function water_cut_model(kij)
    water = DATA["water"]
    cut = CUT.correlations
    records = [water.constants, cut]
    tc = [c.critical_temperature_K for c in records]
    pc = [c.critical_pressure_Pa for c in records]
    mw = [c.molar_mass_kg_per_mol * 1000 for c in records]
    omega = [c.acentric_factor for c in records]
    names = ["water", "n-decane-cut"]
    water_cp = Float64.(water.ideal_gas.coefficients[1][1:5]) .* R
    cut_cp = vcat(Float64.(cut.ideal_gas_cp_over_R), [0.0, 0.0]) .* R
    coeffs = hcat(water_cp, cut_cp)
    ideal = ReidIdeal(names; userlocations=(; a=coeffs[1,:], b=coeffs[2,:], c=coeffs[3,:],
                                              d=coeffs[4,:], e=coeffs[5,:], Mw=mw))
    model = PR(names; idealmodel=ideal, alpha=PRAlpha, mixing=vdW1fRule, translation=NoTranslation,
               userlocations=(; Tc=tc, Pc=pc, Mw=mw, acentricfactor=omega,
                              k=[0.0 kij; kij 0.0], l=zeros(2, 2)),
               reference_state=ReferenceState(:ideal_gas; T0=298.15, P0=100000.0, H0=0.0, S0=0.0))
    @assert Clapeyron.Rgas(model) == R
    for i in 1:2
        @assert isapprox(model.params.a.values[i,i], OA*(R*tc[i])^2/pc[i]; rtol=5e-14)
        @assert isapprox(model.params.b.values[i,i], OB*R*tc[i]/pc[i]; rtol=5e-14)
    end
    return model
end

function phase_record(model, p, t, fraction, x, root)
    props = phase_properties(model, p, t, x, root)
    Dict("fraction" => fraction, "composition" => x,
         "mass_density_kg_m3" => props["mass_density"], "enthalpy_j_mol" => props["h"])
end

function check_stability(model, t, x, root)
    ref = pr_lnf(model, PRESSURE, t, x, root)
    @assert isapprox(volume(model, PRESSURE, t, x), volume(model, PRESSURE, t, x; phase=root); rtol=1e-8)
    @assert minimum(first, pr_grid(model, PRESSURE, t, ref)) >= -1e-9
end

function condenser_case(model, id, feed, amounts, x)
    check_stability(model, INLET_T, feed, :vapour)
    inlet = phase_record(model, PRESSURE, INLET_T, 1.0, feed, :vapour)
    phases = [phase_record(model, PRESSURE, CONDENSER_T, f, z, :liquid) for (f,z) in zip(amounts,x)]
    sort!(phases; by=ph -> ph["mass_density_kg_m3"])
    @assert maximum(abs.(sum(f .* z for (f,z) in zip(amounts,x)) - feed)) < 1e-12
    @assert isapprox(sum(amounts), 1.0; atol=1e-12, rtol=0.0)
    heat_removed = inlet["enthalpy_j_mol"] - sum(ph["fraction"] * ph["enthalpy_j_mol"] for ph in phases)
    @assert heat_removed > 0.0
    return Dict("id" => id, "feed" => feed, "inlet" => inlet, "liquids" => phases, "heat_removed_j_mol" => heat_removed)
end

function decant_main()
    length(ARGS) == 2 && ARGS[1] == "--output" || error("expected --output FILE")
    model = water_cut_model(KIJ)
    # Initial phase amounts are guesses; the 256-bit solve closes the material
    # balances and minimizes residuals in common fugacities of both liquids.
    n0 = [0.0001 0.9; 0.0999 1e-14]
    amounts, x = pr_solve(model, PRESSURE, CONDENSER_T, WET_FEED, [:liquid, :liquid], n0)
    lnf = [pr_lnf(model, PRESSURE, CONDENSER_T, z, :liquid) for z in x]
    @assert maximum(abs.(lnf[1] - lnf[2])) < 1e-9
    for z in x
        check_stability(model, CONDENSER_T, z, :liquid)
    end
    wet = condenser_case(model, "wet", WET_FEED, amounts, x)
    light = first(wet["liquids"])["composition"]
    dry = [0.1 * light[1], 1 - 0.1 * light[1]]
    check_stability(model, CONDENSER_T, dry, :liquid)

    out = Dict("schema" => "a17-petroleum-decant-pr-reference-v1",
               "generator_sha256" => bytes2hex(sha256(read(@__FILE__))),
               "cut_source_sha256" => bytes2hex(sha256(read(CUT_SOURCE))),
               "pressure_Pa" => PRESSURE, "inlet_temperature_K" => INLET_T,
               "condenser_temperature_K" => CONDENSER_T, "kij" => KIJ,
               "cases" => [wet, condenser_case(model, "undersaturated", dry, [1.0], [dry])])
    open(ARGS[2], "w") do io
        JSON3.pretty(io, out)
        println(io)
    end
end

if abspath(PROGRAM_FILE) == @__FILE__
    decant_main()
end
