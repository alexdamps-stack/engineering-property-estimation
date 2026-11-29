# Independent #175 references. The source TP flash and destination PH flash
# use Clapeyron with the shared, matched-parameter caloric adapter.
include(joinpath(@__DIR__, "generate.jl"))

length(ARGS) == 2 && ARGS[1] == "--output" || error("use --output <path>")

function cutter_case(id, source, target, t, p, z, downstream_t)
    ids = ["methane", "propane"]
    kij = [[0.0, 0.01], [0.01, 0.0]]
    src = matched_model(ids, source, kij)
    inlet = Clapeyron.tp_flash2(src, p, t, z)
    h = sum(inlet.fractions[i] * Clapeyron.VT_enthalpy(
        src, inlet.volumes[i], t, inlet.compositions[i]) for i in eachindex(inlet.fractions))
    dst = matched_model(ids, target, kij)
    result = ph_case((; id, ids, z, variant=target, kij, p, target_h=h))
    phases = result["phases"]
    downstream = enthalpy(dst, p, downstream_t, z; phase=:vapour)
    @assert isfinite(downstream)
    Dict("id"=>id, "components"=>ids, "kij"=>kij, "composition"=>z,
        "source"=>source, "destination"=>target, "inlet_T"=>t, "p"=>p,
        "molar_enthalpy"=>h, "outlet_T"=>result["T"],
        "outlet_phase_count"=>length(phases),
        "outlet_vapor_fraction"=>(length(phases) == 2 ? phases[1]["fraction"] : nothing),
        "downstream_T"=>downstream_t, "downstream_h"=>downstream)
end

cases = [
    cutter_case("gas-pr-to-bm", "PR", "PR-BM", 410.0, 4e6, [0.75, 0.25], 450.0),
    cutter_case("split-bm-to-pr", "PR-BM", "PR", 250.0, 3e6, [0.5, 0.5], 420.0),
]
@assert [c["outlet_phase_count"] for c in cases] == [1, 2]
@assert all(abs(c["outlet_T"] - c["inlet_T"]) > 1e-3 for c in cases)

inputs = ["data/source-extracts/components.provisional.json", "validation/julia/Manifest.toml",
    "validation/julia/generate.jl", "validation/julia/generate_stream_cutter.jl"]
output = Dict("schema"=>"stream-cutter-v1", "cases"=>cases,
    "julia"=>string(VERSION), "clapeyron"=>string(pkgversion(Clapeyron)),
    "input_sha256"=>Dict(path=>bytes2hex(sha256(read(joinpath(ROOT, path)))) for path in inputs),
    "tolerances"=>Dict("temperature_K"=>2e-6, "enthalpy_J_per_mol"=>2e-5, "vapor_fraction"=>2e-8))
@assert finite_tree(output)
open(ARGS[2], "w") do io
    JSON3.pretty(io, output)
    println(io)
end
