# Utility air data

- E. W. Lemmon, R. T. Jacobsen, S. G. Penoncello and D. G. Friend,
  *J. Phys. Chem. Ref. Data* 29, 331–385 (2000).
  Table 3 gives the fixed composition, the fixed-point table and Table 9 give
  thermodynamic constants, and Tables 12–13 give the coefficients used in
  `thermo_data::lemmon_air`. Table A2 supplies the verification values on
  the original enthalpy datum. The fixture records the NIST-hosted PDF's SHA-256.
  The extract contains numerical facts and coefficient transcriptions. The
  publication credits the U.S. Secretary of Commerce and AIP.
  [DOI](https://doi.org/10.1063/1.1285884) · [NIST PDF](https://srd.nist.gov/jpcrdreprint/1.1285884.pdf)

- S. Herrmann, H.-J. Kretzschmar and D. P. Gatley, ASHRAE RP-1485 (2009).
  The ambient implementation follows the third-order density virial gas
  formulation and the pressure-virial saturation enhancement. The authors'
  related PTB-CP-3 report reproduces the underlying Hyland–Wexler/Nelson–Sauer
  equations and lists the two mixed third virials in Eqs. (5.111) and (5.112).
  The first mixed second-virial coefficient is taken directly from
  Harvey–Huang Eq. (5) (66.5687 cm³/mol, correcting the PTB transcription).
  [RP-1485 paper](https://doi.org/10.1080/10789669.2009.10390874) ·
  [PTB-CP-3 report](https://thermofluidprop.com/fileadmin/Dateien/KCE-Dateien/PTB_Bericht_Bremerhaven_2009.pdf) ·
  [Harvey–Huang](https://tsapps.nist.gov/publication/get_pdf.cfm?pub_id=50509)
- IAPWS R6-95(2018), Tables 1–3, gives the ideal vapor enthalpy and the
  second and third virial coefficients in the zero-density limit. IAPWS
  R7-97(2012), Region 1 Table 2 and Region 4 Table 34, gives the liquid
  pressure correction, drain enthalpy and pure-water saturation pressure.
  IAPWS G7-04, Eq. (3) and Table 2, supplies the gas solubility coefficients.
  The RP implementation uses the reciprocal mole-weighted Henry constants
  with the 1.01325 convention also recorded in PTB-CP-3 Eq. (5.105).
  IAPWS releases allow reproduction with attribution to the International
  Association for the Properties of Water and Steam.
  [IAPWS-95](https://iapws.org/technical-guidance/release/IAPWS-95) ·
  [IAPWS-IF97](https://iapws.org/technical-guidance/release/IF97-Rev) ·
  [G7-04](https://iapws.org/technical-guidance/release/HenGuide)
- The 2025 ASHRAE Handbook Chapter 1 gives the 28.966 kg/kmol dry-carrier
  molar mass for psychrometric reporting. The independent small numerical
  extract in `utility-humid-air-v1.json` records the source and input hashes
  for selected Handbook and NIST SRD 69 values. The Handbook identifies its
  Table 2 generator as LibHuAirProp (2023). Copyright belongs to the source
  publishers. The extract records calculated numerical values and their locators.
  [ASHRAE Handbook](https://handbook.ashrae.org/Handbooks/F25/SI/F25_Ch01/F25_Ch01_si.aspx) ·
  [NIST SRD 69 water](https://webbook.nist.gov/cgi/cbook.cgi?ID=C7732185&Mask=4)
