# julia --project=validation/julia validation/cosmo/check_cpme_nrtl.jl
include("audit_contacts.jl")

data = JSON3.read(read(joinpath(SOURCE, "cpme-furfural-nrtl-v1.json"), String))
tau = reduce(hcat, data.tau_at_reference)' .* data.tau_temperature_k
alpha = fill(data.alpha, 3, 3) - data.alpha * I
masses = Float64.(data.molar_masses_g_mol)
model = NRTL(String.(data.component_order); puremodel=BasicIdeal,
             userlocations=(a=zeros(3, 3), b=Matrix(tau), c=Matrix(alpha), Mw=masses))
for extract_fraction in (0.25, 0.5, 0.75)
    maximum_error = zeros(3)
    hits = zeros(Int, 3)
    for row in data.cases
        extract = extract_fraction .* row.extract_mass_fractions ./ masses
        raffinate = (1 - extract_fraction) .* row.raffinate_mass_fractions ./ masses
        feed = normalize(extract + raffinate)
        measured_recovery = extract ./ (extract + raffinate)
        gamma(x) = log.(activity_coefficient(model, 100250.0, row.temperature_k, x))
        split = contact(feed, measured_recovery, gamma)
        @assert split !== nothing (row.row, extract_fraction)
        recovery = split.beta .* split.y ./ feed
        abs_error = abs.(recovery ./ measured_recovery .- 1)
        maximum_error = max.(maximum_error, abs_error)
        hits += abs_error .<= 0.05
        if extract_fraction == 0.5 && row.row == 9
            expected = [0.8625796412055112, 0.009263436263740817, 0.9932548772401752]
            @assert norm(recovery - expected, Inf) < 2e-7
        end
    end
    @assert hits[1] == hits[3] == length(data.cases)
    @printf("Extract mass %.0f%%: recovery errors within 5%% %s, max error %% %s\n",
            100 * extract_fraction, hits, round.(100 * maximum_error, digits=2))
end
