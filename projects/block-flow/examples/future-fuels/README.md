
# Future fuels, terminals and pipelines

Open a case with **File > Open** in Block Flow & Sankey, then choose **Mass Sankey**, **Energy Sankey** where listed, or the balance table. Each native file has tagged blocks and a closed baseline on the stated basis. Case IDs match the [drawings](source/Future%20fuels,%20terminals%20and%20pipelines%20-%20Block%20flows.pdf) and [calculation workbook](source/Future%20fuels,%20terminals%20and%20pipelines.xlsx).

| Case | Native document | What the balance shows |
|---|---|---|
| F01 | [PEM hydrogen](f01-pem-hydrogen.balance.json) | Net water, 2,000 kg/h dry H₂, dry O₂ and 104 MW of PEM electricity. The LHV energy balance shows the unallocated portion of electrical input as a remainder. |
| F02 | [E-methanol recycle](f02-e-methanol-recycle.balance.json) | Fixed baseline recycle cut, 2% purge, total condensable recovery and 3,022.83 kg/h methanol. |
| F03 | [Ammonia synthesis](f03-ammonia-synthesis.balance.json) | Fixed baseline recycle cut, 4% purge, ideal NH₃ recovery and 2,160.89 kg/h ammonia. |
| F04 | [E-SAF carbon allocation](f04-e-saf-carbon.balance.json) | Carbon-only Sankey. The jet cut carries 475.6356 kg C/h, equivalent to 562.122 kg/h on the worksheet's C₁₂H₂₆ basis. Read displayed mass rates as kg C/h. |
| F05 | [E-methane](f05-e-methane.balance.json) | Methanation and water knockout. The dry export boundary is upstream of optional upgrading. The workbook calculates 79.17 mol% CH₄ there. |
| T01 | [Ammonia terminal](t01-ammonia-terminal.balance.json) | Six-hour unloading-rate balance with 230 kg/h vapor, condensate return, and net liquid accumulation shown at an inventory boundary. |
| T02 | [Methanol terminal](t02-methanol-terminal.balance.json) | Rates averaged over 14 hours of sequential receipt and loading. The inventory boundary accounts for a net gain of 840 t, or 60 t/h on this basis. |
| T03 | [LNG terminal](t03-lng-terminal.balance.json) | Liquid send-out and recovered boil-off, with 58.333 MW vaporizer duty and 100 kW storage heat relative to the stored-liquid enthalpy reference. |
| T04 | [Liquid hydrogen terminal](t04-liquid-hydrogen-terminal.balance.json) | Liquid dispatch and 121.076 kg/h boil-off, with separate storage and vaporizer heat inputs. |
| P01 | [Dedicated hydrogen pipeline](p01-hydrogen-pipeline.balance.json) | Steady 2,000 kg/h delivery. The 60 bara inlet and 59.353 bara outlet are workbook results used to label the BFD. |
| P02 | [Hydrogen linepack, hour 4](p02-hydrogen-linepack-hour-4.balance.json) | 2,000 kg/h inflow and 100 kg/h from inventory support 2,100 kg/h withdrawal. The workbook carries the hourly pressure profile. |
| P03 | [Hydrogen and methane blending](p03-hydrogen-methane-blending.balance.json) | Mass and chemical-energy mixing. The workbook derives 9.091 mol% H₂ and a 2.926% share of LHV energy. |
| P04 | [Methanol transfer and pumping](p04-methanol-transfer-pump.balance.json) | 120 t/h instantaneous loading. The mechanical-energy Sankey splits 26.169 kW of shaft work among pump loss, friction and delivery energy. |
| P05 | [Dense-phase CO₂ pipeline](p05-dense-phase-carbon-dioxide.balance.json) | 30 kg/s flow. The workbook supplies the 103.591 bara fixed-density outlet benchmark and the suggested EOS phase-check variant. |

The five energy examples are F01, T03, T04, P03 and P04. Each uses its stated energy reference. T03 and T04 infer steady liquid make-up from send-out plus generated boil-off. F02 and F03 use a fixed return rate from the baseline workbook to break the recycle dependency.

These documents use the app's balance-and-routing model. Reaction conversion, phase checks, hydraulics and time integration stay in the workbook or a process simulator. When comparing a different case, update the affected fixed rates from that calculation before checking the native balance. For cross-case comparisons, use the same flow basis in F01/P01/P02 and the instantaneous T02 loading rate in P04.
