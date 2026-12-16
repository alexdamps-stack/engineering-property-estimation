# Opt-in project inputs fitted with Clapeyron. No simulator outputs or KPI
# targets enter the fit. Use only the named calibration rows.
include("generate_srk.jl")

const TIE_LINES = joinpath(ROOT, "data/source-extracts/methane-propane-vle-v1.json")
const K_BOUNDS = (-0.10, 0.10)

binary_matrix(k) = [[0.0, k], [k, 0.0]]

function log_fugacity_error(model, row)
    x = [row.liquid_methane_mole_fraction, 1 - row.liquid_methane_mole_fraction]
    y = [1 - row.vapor_propane_mole_fraction, row.vapor_propane_mole_fraction]
    p, t = row.pressure_Pa, row.temperature_K
    fugacity_x = x .* fugacity_coefficient(model, p, t, x; phase=:liquid)
    fugacity_y = y .* fugacity_coefficient(model, p, t, y; phase=:vapour)
    return sum(abs2, log.(fugacity_y ./ fugacity_x))
end

function fit_interaction(ids, rows, variant)
    function loss(k)
        kij = binary_matrix(k)
        model = variant == "SRK" ? matched_srk(ids, kij) : matched_model(ids, variant, kij)
        sum(row -> log_fugacity_error(model, row), rows) / (2 * length(rows))
    end
    # Locate an interior minimum and refine the neighbouring grid interval.
    grid = range(K_BOUNDS...; length=21)
    scores = loss.(grid)
    i = argmin(scores)
    @assert 1 < i < length(grid)
    a, b = grid[i-1], grid[i+1]
    ratio = (sqrt(5) - 1) / 2
    c, d = b - ratio * (b - a), a + ratio * (b - a)
    fc, fd = loss(c), loss(d)
    while b - a > 1e-10
        if fc <= fd
            b, d, fd = d, c, fc
            c = b - ratio * (b - a)
            fc = loss(c)
        else
            a, c, fc = c, d, fd
            d = a + ratio * (b - a)
            fd = loss(d)
        end
    end
    k = round((a + b) / 2; digits=8)
    Dict("kij" => binary_matrix(k), "calibration_log_fugacity_rms" => sqrt(loss(k)),
        "zero_kij_calibration_log_fugacity_rms" => sqrt(loss(0.0)))
end

function generate_interactions(output_path)
    @assert VERSION == v"1.11.7" && pkgversion(Clapeyron) == v"0.6.30"
    data = JSON3.read(read(TIE_LINES, String))
    rows = filter(row -> row.row in data.calibration_rows, data.rows)
    @assert length(rows) == length(data.calibration_rows)
    inputs = (TIE_LINES, SOURCE, joinpath(@__DIR__, "generate.jl"),
        joinpath(@__DIR__, "generate_srk.jl"), joinpath(@__DIR__, "Manifest.toml"), @__FILE__)
    output = Dict("schema" => "methane-propane-kij-v1", "components" => data.components,
        "interaction_source" => "May et al. (2015) methane/propane VLE, fitted with Clapeyron 0.6.30; opt-in isotherm fit v1",
        "julia_version" => string(VERSION), "clapeyron_version" => string(pkgversion(Clapeyron)),
        "basis" => "Constant symmetric kij, a12=(1-kij)*sqrt(a1*a2), no covolume interaction or translation. Full matrix in component order.",
        "fit_objective" => "Unweighted RMS of log(y_i*phi_i^V/(x_i*phi_i^L)) at measured T,p,x,y; two components per tie line",
        "fit_kij_bounds" => collect(K_BOUNDS), "calibration_rows" => data.calibration_rows,
        "calibration_temperature_K" => collect(extrema(row.temperature_K for row in rows)),
        "calibration_pressure_Pa" => collect(extrema(row.pressure_Pa for row in rows)),
        "input_sha256" => Dict(replace(relpath(p,ROOT),'\\'=>'/')=>bytes2hex(sha256(read(p))) for p in inputs),
        "models" => Dict(variant => fit_interaction(data.components, rows, variant) for variant in ("PR", "PR-BM", "SRK")))
    @assert finite_tree(output)
    open(output_path, "w") do io
        JSON3.pretty(io, output)
        println(io)
    end
end

if abspath(PROGRAM_FILE) == @__FILE__
    length(ARGS) == 2 && ARGS[1] == "--output" || error("usage: fit_methane_propane_kij.jl --output candidate.json")
    generate_interactions(ARGS[2])
end
