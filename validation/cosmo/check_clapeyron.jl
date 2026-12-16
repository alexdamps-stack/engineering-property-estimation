# julia --project=validation/julia validation/cosmo/check_clapeyron.jl
using Clapeyron, JSON3

VERSION == v"1.11.7" || error("Julia 1.11.7 is required")
pkgversion(Clapeyron) == v"0.6.30" || error("Clapeyron 0.6.30 is required")
const PROFILES = joinpath(@__DIR__, "../../data/source-extracts/cosmo-sac-pyscf-v1")

function profile(cid)
    lines = readlines(joinpath(PROFILES, "$cid.sigma"))
    header = JSON3.read(chopprefix(lines[1], "# meta: "))
    areas = [parse(Float64, split(line)[2]) for line in lines[4:end]]
    @assert length(areas) == 153
    (; areas, area = sum(areas), volume = header["volume [A^3]"],
       epsilon = header["disp. e/kB [K]"])
end

function binary(ids, cids, water, acceptor, donor; t, x)
    molecules = profile.(cids)
    vectorparam(name, bins) = Clapeyron.SingleParam(name, ids, [m.areas[bins] for m in molecules])
    param(name, values) = Clapeyron.SingleParam(name, ids, collect(values))
    base = (
        vectorparam("Pnhb", 1:51), vectorparam("POH", 52:102),
        vectorparam("POT", 103:153),
    )
    a = param("A", [m.area for m in molecules])
    v = param("V", [m.volume for m in molecules])
    pure = Clapeyron.init_puremodel(Clapeyron.BasicIdeal, ids, String[], false)
    ca = Clapeyron.COSMOSAC10Param(base..., v, a)
    cd = Clapeyron.COSMOSACdspParam(
        base..., param("epsilon", [m.epsilon for m in molecules]), v, a,
        param("water", water), param("COOH", [0, 0]), param("hb_acc", acceptor),
        param("hb_don", donor),
    )
    sac = Clapeyron.COSMOSAC10(ids, ca, pure, 1e-12, String[])
    dsp = Clapeyron.COSMOSACdsp(ids, cd, pure, 1e-12, String[])
    base_logs = log.(activity_coefficient(sac, 101300.0, t, x))
    dsp_logs = log.(activity_coefficient(dsp, 101300.0, t, x))
    @assert all(isfinite, base_logs) && all(isfinite, dsp_logs)
    sign = water == [1, 0] && acceptor == [0, 1] && donor == [0, 0] ? -1 : 1
    e1, e2 = getproperty.(molecules, :epsilon)
    @assert maximum(abs.(dsp_logs .- base_logs .-
        sign * 0.27027 * ((e1 + e2) / 2 - sqrt(e1 * e2)) * (1 .- x).^2)) < 1e-10
    println("$ids at $t K, x=$x")
    println("  Clapeyron COSMOSAC10 ln(gamma) = $base_logs")
    println("  Clapeyron COSMOSACdsp ln(gamma) = $dsp_logs")
    return base_logs
end

binary(["methanol", "water"], [887, 962], [0, 1], [1, 0], [1, 0];
       t=323.15, x=[0.2842, 0.7158])
binary(["water", "n-formylmorpholine"], [962, 20417], [1, 0], [0, 1], [0, 0];
       t=308.15, x=[0.3, 0.7])

fixture = JSON3.read(read(joinpath(@__DIR__, "../fixtures/cosmo-sac-pyscf-v1.json"), String))
probe = fixture.clapeyron_neutral_probe
neutral = binary(["benzene", "n-hexane"], [241, 8058], [0, 0], [0, 0], [0, 0];
                 t=probe.temperature_k, x=collect(probe.x))
@assert maximum(abs.(neutral .- probe.ln_gamma)) < fixture.tolerances.ln_gamma

# In this pin the mixed OH–OT coefficient is present in just one orientation.
w1 = Clapeyron.ΔW(-0.02, 0.02, 2, 3, 308.15)
w2 = Clapeyron.ΔW(-0.02, 0.02, 3, 2, 308.15)
@assert w1 != w2
println("Clapeyron OH/OT exchange energy over R in opposite orientations (K) = $((w1, w2))")
