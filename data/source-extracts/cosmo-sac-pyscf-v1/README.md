# Kim–Kwon PySCF COSMO-SAC data extract

Copyright © 2026 Tae Hyun Kim and Joseph Sang-Il Kwon. The nine profiles and refit parameters are distributed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The upstream data notice and publication provide attribution. The files are copied byte for byte from the Zenodo release. This extract renames `sequential_final_params.json` to `params.json` and omits the other compounds. [Upstream data license](https://github.com/Danny-Taehyun-Kim/PySCF-Sigmaprofile-COSMO-SAC/blob/764075efc3943bc74666def74ad49e66cf143e62/data/LICENSE), [dataset DOI](https://doi.org/10.5281/zenodo.20672192), [AIChE Journal paper](https://doi.org/10.1002/aic.70652)

The archive `sigma_profiles_main_raw.tar.gz` has MD5 `ac8d1876b543a3b005f86965bd4e457a`. Extract the nine `main/<CID>.sigma` members listed below. SHA-256 for each extracted file and for the refit is recorded in the [independent fixture](../../../validation/fixtures/cosmo-sac-pyscf-v1.json).

| Model ID | PubChem CID | CAS | Dispersion class | ε/kB (K) |
|---|---:|---|---|---:|
| benzene | 241 | 71-43-2 | NHB | 117.465 |
| n-hexane | 8058 | 110-54-3 | NHB | 115.7023 |
| sulfolane | 31347 | 126-33-0 | HB-ACCEPTOR | unavailable |
| n-formylmorpholine | 20417 | 4394-85-8 | HB-ACCEPTOR | 85.040975 |
| methanol | 887 | 67-56-1 | HB-DONOR-ACCEPTOR | 76.889467 |
| water | 962 | 7732-18-5 | H2O | 70.759533 |
| furfural | 7362 | 98-01-1 | HB-ACCEPTOR | 95.984071 |
| 2-methyltetrahydrofuran | 7301 | 96-47-9 | HB-ACCEPTOR | 112.354983 |
| cyclopentyl-methyl-ether | 138539 | 5614-37-9 | HB-ACCEPTOR | 112.833171 |

The database uses PubChemQC PM6 geometries and PySCF 2.11.0 at BP86/def2-SVP in the conductor-screening limit. It applies the Hsieh averaging and binning convention. Each file has three consecutive blocks of 51 bins (NHB, OH, OT). Each block spans −0.025 to +0.025 e/Å² in steps of 0.001 e/Å². The second column gives bin area in Å². Molecular cavity volume is in Å³ and averaging radius is in Å. The sum of the bin areas is used for normalization and size, as in cCOSMO DirectImport. [PySCF profile dictionary](https://github.com/Danny-Taehyun-Kim/PySCF-Sigmaprofile-COSMO-SAC/blob/764075efc3943bc74666def74ad49e66cf143e62/DATA_DICT.md)

The five refit parameters are the released `final_params` values. The electrostatic and hydrogen-bond coefficients are in kcal·Å⁴/(mol·e²). The temperature-dependent coefficient has an extra K² to cancel its 1/T² factor. They apply to the PySCF profiles and the symmetric three-profile exchange model. The release fits these coefficients to infinite-dilution activity data. The epsilon header is inherited from the molecular dispersion calculation and was outside that fit. Missing ε/kB for sulfolane blocks the dispersion experiment for mixtures containing it. Hsieh's 2014 atom parameterization also lacks a sulfur entry. [Hsieh, Lin and Vrabec, 2014 and erratum](https://mb.uni-paderborn.de/fileadmin-mb/tdy/Publikationen/Veroeffentlichungen/COSMO-SAC-dsp.pdf)

The [extraction benchmark](../cosmo-extraction-v1.json) records selected factual endpoints from Mahmoudi and Lotfollahi. Its archived source JSON stays external. The component mapping uses the PubChem CIDs above, and the solvent molar masses in the benchmark are the PubChem values. Benzene and n-hexane molar masses are the values in Kim–Kwon's sample index. [ThermoML record](https://trc.nist.gov/ThermoML/10.1016/j.jct.2009.10.010.html), [sulfolane](https://pubchem.ncbi.nlm.nih.gov/compound/31347), [N-formylmorpholine](https://pubchem.ncbi.nlm.nih.gov/compound/20417), [sample index](https://github.com/Danny-Taehyun-Kim/PySCF-Sigmaprofile-COSMO-SAC/blob/764075efc3943bc74666def74ad49e66cf143e62/examples/sample_index.csv)

The [furfural extraction benchmark](../cosmo-furfural-extraction-v1.json) uses rows 8, 19 and 30 from ThermoML blocks 10 and 11. The molar masses are from `sigma_profile_index.parquet` in the same Zenodo release. The 2-methyltetrahydrofuran row describes one enantiomer. The benchmark uses its surface profile for the achiral mixture. [Furfural ThermoML record](https://trc.nist.gov/ThermoML/10.1016/j.jct.2017.02.016.html)
