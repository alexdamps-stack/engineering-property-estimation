# Independent source TP and destination PH references for #754.
include("generate.jl")

module ActivityReference
include("generate_nrtl.jl")
end

function cutter_model(ids, variant, kij)
    variant == "SRK" || return matched_model(ids, variant, kij)
    pr = matched_model(ids, "PR", kij)
    constants = [DATA[id].constants for id in ids]
    model = RK(ids; alpha=SoaveAlpha, idealmodel=Clapeyron.idealmodel(pr),
        translation=NoTranslation, mixing=vdW1fRule,
        userlocations=(; Tc=Float64.([c.critical_temperature_K for c in constants]),
            Pc=Float64.([c.critical_pressure_Pa for c in constants]),
            Mw=Float64.([c.molar_mass_kg_per_mol for c in constants]) .* 1000,
            acentricfactor=Float64.([c.acentric_factor for c in constants]),
            k=hcat(kij...), l=zeros(length(ids), length(ids))),
        reference_state=ReferenceState(:ideal_gas; T0=298.15, P0=100000.0, H0=0.0, S0=0.0))
    @assert Clapeyron.Rgas(model) == R
    @assert Clapeyron.α_m(model, model.alpha) == (0.480, 1.574, -0.176)
    for (i,c) in enumerate(constants)
        tc, pc = c.critical_temperature_K, c.critical_pressure_Pa
        @assert isapprox(model.params.a.values[i,i], 0.4274802335403414*(R*tc)^2/pc; rtol=5e-14)
        @assert isapprox(model.params.b.values[i,i], 0.08664034996495772*R*tc/pc; rtol=5e-14)
    end
    for pure in split_model(Clapeyron.idealmodel(model))
        @assert abs(enthalpy(pure, 100000.0, 298.15)) < 1e-8
    end
    return model
end

function cubic_state(model, flash)
    t, p = flash.data.T, flash.data.p
    phases = [
        Dict("fraction"=>flash.fractions[i], "composition"=>flash.compositions[i],
            "h"=>Clapeyron.VT_enthalpy(model, flash.volumes[i], t, flash.compositions[i]),
            "phase"=>(p * flash.volumes[i] / (R*t) < 0.25 ? "liquid" : "vapor"))
        for i in sortperm(flash.volumes; rev=true) if flash.fractions[i] > 0
    ]
    return Dict("T"=>t, "h"=>sum(ph["fraction"]*ph["h"] for ph in phases), "phases"=>phases)
end

function nrtl_state(ids, t, p, z)
    order = [findfirst(==(id), ids) for id in ActivityReference.IDS]
    state = ActivityReference.tp_case(t, p, z[order])
    return Dict("T"=>t, "h"=>state["h"], "phases"=>[
        Dict("fraction"=>ph["fraction"], "composition"=>ph["composition"][invperm(order)],
            "h"=>ph["state"]["h"], "phase"=>ph["phase"]) for ph in state["phases"]])
end

function cutter_pair(id, source, destination, t, p, source_ids, target_ids, z; binary_kij=0.01)
    kij(ids) = [[i == j ? 0.0 : binary_kij for j in ids] for i in ids]
    target_z = [sum(z[i] for i in eachindex(z) if source_ids[i] == component; init=0.0)
        for component in target_ids]
    @assert sum(target_z) ≈ 1.0
    input = if source == "NRTL-IG"
        nrtl_state(source_ids, t, p, z)
    else
        model = cutter_model(source_ids, source, kij(source_ids))
        cubic_state(model, Clapeyron.tp_flash2(model, p, t, z))
    end
    h = input["h"]
    output = if destination == "NRTL-IG"
        temperature = ActivityReference.bisect(
            T -> nrtl_state(target_ids, Float64(T), p, target_z)["h"] - h, 273.16, 450.0)
        nrtl_state(target_ids, Float64(temperature), p, target_z)
    else
        model = cutter_model(target_ids, destination, kij(target_ids))
        cubic_state(model, ph_flash(model, p, h, target_z; atol=1e-12, rtol=1e-14, max_iters=200))
    end
    @assert abs(output["h"] - h) <= 1e-8 * max(abs(h), 1.0) id
    println(id, " ", [ph["phase"] for ph in input["phases"]], " -> ",
        [ph["phase"] for ph in output["phases"]], " at ", output["T"], " K")
    Dict("id"=>id, "source"=>source, "destination"=>destination, "p"=>p, "z"=>z,
        "source_ids"=>source_ids, "target_ids"=>target_ids,
        "source_kij"=>kij(source_ids), "target_kij"=>kij(target_ids),
        "inlet"=>input, "outlet"=>output)
end

length(ARGS) == 2 && ARGS[1] == "--output" || error("use --output <path>")
@assert VERSION == v"1.11.7" && pkgversion(Clapeyron) == v"0.6.30"
hydrocarbons = ["methane", "propane"]
ternary = ["methane", "ethane", "propane"]
alcohol = ["methanol", "water"]
cases = Any[
    cutter_pair("reordered-pr-to-bm", "PR", "PR-BM", 250.0, 3e6,
        hydrocarbons, reverse(hydrocarbons), [0.4, 0.6]),
    cutter_pair("zero-source-component", "PR", "SRK", 300.0, 3e6,
        ["ethane"; hydrocarbons], hydrocarbons, [0.0, 0.05, 0.95]),
    cutter_pair("zero-destination-component", "SRK", "PR", 250.0, 3e6,
        hydrocarbons, ["ethane"; hydrocarbons], [0.6, 0.4]),
]
for (source, destination) in (("PR", "SRK"), ("SRK", "PR"), ("PR-BM", "SRK"), ("SRK", "PR-BM"))
    for (phase, t, p, ids, z) in (
        ("vapor", 425.0, 5e6, ternary, [0.8, 0.1, 0.1]),
        ("liquid", 250.0, 1e6, hydrocarbons, [0.0, 1.0]),
        ("vle", 250.0, 3e6, ternary, [0.5, 0.15, 0.35]))
        push!(cases, cutter_pair("$source-to-$destination-$phase", source, destination,
            t, p, ids, reverse(ids), z))
    end
end
for (source, destination) in (("PR", "NRTL-IG"), ("NRTL-IG", "PR"))
    for (phase, t, z) in (("vapor", 405.0, [0.1, 0.9]), ("liquid", 302.0, [0.9, 0.1]),
                         ("vle", 354.0, [0.5, 0.5]))
        push!(cases, cutter_pair("$source-to-$destination-$phase", source, destination,
            t, 1e5, alcohol, reverse(alcohol), z; binary_kij=0.0))
    end
end
inputs = ["data/source-extracts/components.provisional.json",
    "data/source-extracts/liquid-nrtl.provisional.json",
    "validation/julia/generate.jl", "validation/julia/generate_nrtl.jl"]
output = Dict("schema"=>"stream-cutter-pairs-v1", "cases"=>cases,
    "julia"=>string(VERSION), "clapeyron"=>string(pkgversion(Clapeyron)),
    "generator_sha256"=>bytes2hex(sha256(read(@__FILE__))),
    "manifest_sha256"=>bytes2hex(sha256(read(joinpath(@__DIR__, "Manifest.toml")))),
    "input_sha256"=>Dict(path=>bytes2hex(sha256(read(joinpath(ROOT, path)))) for path in inputs),
    "tolerances"=>Dict("temperature"=>[2e-6, 0.0], "h"=>[2e-5, 0.0],
        "fraction"=>[2e-8, 0.0], "composition"=>[2e-8, 0.0]))
@assert finite_tree(output)
open(ARGS[2], "w") do io
    JSON3.pretty(io, output)
    println(io)
end
