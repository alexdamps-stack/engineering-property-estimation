# Independent NRTL-PR references. Clapeyron evaluates PR, NRTL, psat and
# densities. A two-variable Newton solve enforces both fugacity equations.
include("generate_nrtl.jl")
module CubicReference
include("generate.jl")
end

const VAP = CubicReference.matched_model(IDS, "PR", [[0.0, 0.0], [0.0, 0.0]])
const PURE_VAP = split_model(VAP)
const MEAS = joinpath(ROOT, "data/source-extracts/methanol-water-nrtl-pr-validation-v1.json")
const FORMULATION_SOURCES = [
    GAS, LIQ, MEAS, joinpath(@__DIR__, "generate.jl"), joinpath(@__DIR__, "generate_nrtl.jl")
]

binary(x) = [x, 1-x]
sigmoid(a) = 1 / (1 + exp(-a))
logit(x) = log(x / (1-x))
lnphi(m, T, p, x) = log.(fugacity_coefficient(m, p, T, x; phase=:vapour))
lnf0(T) = [log(psat(id, T)) + only(lnphi(m, T, psat(id, T), [1.0]))
           for (id,m) in zip(IDS, PURE_VAP)]

function fugacity_mismatch(T, p, x, y, standards=lnf0(T))
    log.(x) .+ lngamma(ACT, T, x) .+ standards .- log.(y) .- log(p) .- lnphi(VAP, T, p, y)
end

function solve_equations(evaluate, u)
    step = 1e-4
    for _ in 1:50
        residual = evaluate(u)
        maximum(abs, residual) < 1e-13 && return u
        jacobian = hcat(((evaluate(u + du) - evaluate(u - du)) / (2step)
                        for du in ([step, 0.0], [0.0, step]))...)
        u -= jacobian \ residual
    end
    error("reference VLE solve failed")
end

function bubble_pr(T, x)
    standards = lnf0(T)
    ideal_fugacities = binary(x) .* exp.(lngamma(ACT, T, binary(x)) .+ standards)
    p0 = sum(ideal_fugacities)
    f(u) = fugacity_mismatch(T, exp(u[1]), binary(x), binary(sigmoid(u[2])), standards)
    u = solve_equations(f, [log(p0), logit(ideal_fugacities[1]/p0)])
    exp(u[1]), sigmoid(u[2])
end

function tieline_pr(T, p)
    standards = lnf0(T)
    f(u) = fugacity_mismatch(T, p, binary(sigmoid(u[1])), binary(sigmoid(u[2])), standards)
    sigmoid.(solve_equations(f, logit.([0.3, 0.7])))
end

function pure_saturation_caloric(T, i)
    m, id = PURE_VAP[i], IDS[i]
    p = psat(id, T)
    v = volume(m, p, T; phase=:vapour)
    dpsat = FD.derivative(t -> psat(id, t), T)
    h = enthalpy(m, p, T; phase=:vapour) - T*v*dpsat
    s = entropy(m, p, T; phase=:vapour) - v*dpsat
    h, s
end

function liquid_pr(T, p, x)
    ex = excess_record(ACT, T, x)
    hs = [pure_saturation_caloric(T, i) for i in eachindex(x)]
    # Five-point derivative along the measured psat ancillary curve. This
    # avoids the engine's exact chain rule involving PR pressure derivatives.
    h_i(t, i) = first(pure_saturation_caloric(t, i))
    dt = 0.02
    cps = [(h_i(T-2dt, i) - 8h_i(T-dt, i) + 8h_i(T+dt, i) - h_i(T+2dt, i)) / (12dt)
           for i in eachindex(x)]
    Dict("h" => sum(x .* first.(hs)) + ex["h_excess"],
         "s" => sum(x .* last.(hs)) + ex["s_excess"] - R*sum(x .* log.(x)),
         "cp" => sum(x .* cps) + ex["cp_excess"],
         "molar_volume" => sum(x[i] * volume(RHO[IDS[i]], P0, T, [1.0]) for i in eachindex(x)),
         "ln_phi" => lngamma(ACT, T, x) .+ lnf0(T) .- log(p))
end

function main_nrtl_pr()
    length(ARGS) == 2 && ARGS[1] == "--output" ||
        error("usage: julia --project=validation/julia validation/julia/generate_nrtl_pr.jl --output candidate.json")
    @assert VERSION == v"1.11.7" && pkgversion(Clapeyron) == v"0.6.30"
    measured = JSON3.read(read(MEAS, String))
    bubbles = map(measured.bubble_pressure.rows) do row
        T, x = row.T, row.x
        p, y = bubble_pr(T, x)
        Dict("T"=>T, "x"=>x, "y"=>y, "p"=>p, "p_measured"=>row.p,
             "p_nrtl_ig"=>Float64(first(bubble_p(T, binary(x)))))
    end
    splits = map(measured.tie_lines.rows) do row
        T, p, z = row.T, row.p, (row.x + row.y)/2
        x,y = tieline_pr(T, p)
        beta = (z-x)/(y-x)
        @assert 0 < beta < 1
        xl, yv = binary(x), binary(y)
        Dict("T"=>T, "p"=>p, "z"=>z, "x"=>x, "y"=>y, "beta"=>beta,
             "x_measured"=>row.x, "y_measured"=>row.y, "beta_from_measured_tie_line"=>0.5,
             "liquid"=>liquid_pr(T, p, xl),
             "vapor"=>CubicReference.phase_properties(VAP, p, T, yv, :vapour))
    end
    output = Dict("schema"=>"nrtl-pr-reference-v1", "julia_version"=>string(VERSION),
        "clapeyron_version"=>string(pkgversion(Clapeyron)),
        "input_sha256"=>Dict(replace(relpath(p,ROOT), '\\'=>'/')=>bytes2hex(sha256(read(p))) for p in FORMULATION_SOURCES),
        "generator_sha256"=>bytes2hex(sha256(read(@__FILE__))),
        "manifest_sha256"=>bytes2hex(sha256(read(joinpath(@__DIR__, "Manifest.toml")))),
        "formulation"=>"Exact PR76 vapor, explicit zero kij; ChemSep NRTL; CoolProp psat; pure PR phi at psat; omitted Poynting; pure ideal-gas NASA7 reference (298.15 K, 1 bar).",
        # Numerical agreement budgets from A7 and its PR homogeneous counterpart.
        "tolerances"=>Dict("p"=>[0.0, 1e-10], "composition"=>[1e-10, 1e-9],
            "fraction"=>[1e-9, 0.0], "h"=>[2e-5, 2e-9], "s"=>[2e-7, 2e-9],
            "cp"=>[2e-5, 2e-8], "molar_volume"=>[1e-12, 2e-9], "ln_phi"=>[2e-9, 2e-9]),
        "bubble"=>bubbles, "split"=>splits)
    open(ARGS[2], "w") do io
        JSON3.pretty(io, output)
        println(io)
    end
end

main_nrtl_pr()
