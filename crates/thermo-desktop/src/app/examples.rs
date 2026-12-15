use eframe::egui::{self, Context, Id, Modal, accesskit::Role};
use flowsheet_project::Project;

struct Example {
    name: &'static str,
    edit: &'static str,
    guide: &'static str,
    modes: &'static [Mode],
}

#[derive(Debug)]
pub(super) struct Mode {
    name: &'static str,
    json: &'static str,
    expected: &'static str,
}

macro_rules! mode {
    ($name:literal, $file:literal, $expected:literal) => {
        Mode {
            name: $name,
            json: include_str!(concat!("../../../../examples/", $file, ".flowsheet.json")),
            expected: $expected,
        }
    };
}

const STRESS_GUIDE: &str = "examples/stress-tests/README.md";
const CALCIUM_GUIDE: &str = "docs/calcium-looping.md";
const CARRIER_GUIDE: &str = "examples/stress-tests/carrier-terminal-results.md";

const EXAMPLES: &[Example] = &[
    Example {
        name: "Methanol synthesis and dispatch",
        edit: "In Dispatch routing, set Fraction to out 1 to 50%. The berth and pipeline then share stabilized methanol equally.",
        guide: STRESS_GUIDE,
        modes: &[
            mode!(
                "Berth priority",
                "stress-tests/methanol-standard",
                "Stabilized methanol is 99.588 mol% methanol."
            ),
            mode!(
                "Pipeline priority",
                "stress-tests/methanol-tight",
                "Stabilized methanol is 99.858 mol% methanol."
            ),
        ],
    },
    Example {
        name: "Condensate stabilization",
        edit: "In Cold box, lower Outlet temperature by 1 K and compare cooling duty and sales gas composition.",
        guide: STRESS_GUIDE,
        modes: &[
            mode!(
                "Standard",
                "stress-tests/condensate-standard",
                "Residue gas is 86.142 mol% methane."
            ),
            mode!(
                "Tight",
                "stress-tests/condensate-tight",
                "Residue gas is 89.156 mol% methane."
            ),
        ],
    },
    Example {
        name: "Shift and hydrogen purification",
        edit: "In Purge divider, set Fraction to out 1 to 50% and compare CO reaction extent and product hydrogen mole fraction.",
        guide: STRESS_GUIDE,
        modes: &[
            mode!(
                "Standard",
                "stress-tests/hydrogen-standard",
                "Product is 98.806 mol% hydrogen."
            ),
            mode!(
                "Tight",
                "stress-tests/hydrogen-tight",
                "Product is 99.838 mol% hydrogen."
            ),
        ],
    },
    Example {
        name: "Kerosene finishing",
        edit: "In Interface cut, switch Fraction to out 1 between 3.125% and 6.25%. These represent 15 and 30 minutes over eight hours. Compare saleable and slop flows.",
        guide: "examples/stress-tests/kerosene-results.md",
        modes: &[
            mode!(
                "Direct dispatch",
                "stress-tests/kerosene-direct",
                "Saleable kerosene is about 48.44 t/h at 0.01700 mass% olefin."
            ),
            mode!(
                "Skid-priority finishing",
                "stress-tests/kerosene-finishing",
                "Saleable kerosene is about 46.89 t/h at 0.00950 mass% olefin."
            ),
        ],
    },
    Example {
        name: "Calcium looping",
        edit: "In Hydrogen supply, raise Molar flow by 1 mol/s. Compare the gas recycle and CO product.",
        guide: CALCIUM_GUIDE,
        modes: &[
            mode!(
                "Integrated standard",
                "stress-tests/calcium-looping-standard",
                "Carbonator capture is 95.102%, and dry utilization feed is 95.672 mol% CO₂."
            ),
            mode!(
                "Integrated tight",
                "stress-tests/calcium-looping-tight",
                "Carbonator capture is 99.410%, and dry utilization feed is 99.736 mol% CO₂."
            ),
            mode!(
                "Explicit standard",
                "stress-tests/calcium-looping-explicit-standard",
                "The sorbent recycle closes at 95.102% carbonator capture."
            ),
            mode!(
                "Explicit tight",
                "stress-tests/calcium-looping-explicit-tight",
                "The sorbent recycle closes at 99.410% carbonator capture."
            ),
        ],
    },
    Example {
        name: "Calcium with dry stack collection",
        edit: "In Baghouse, raise Gas pressure drop by 10 Pa and compare outlet pressure and fines.",
        guide: "docs/dry-particulate-collection.md",
        modes: &[
            mode!(
                "Standard",
                "stress-tests/calcium-looping-dusty-standard",
                "Treated stack fines are below 10 mg/m³ at actual conditions."
            ),
            mode!(
                "Tight",
                "stress-tests/calcium-looping-dusty-tight",
                "Treated stack fines are below 1 mg/m³ at actual conditions."
            ),
        ],
    },
    Example {
        name: "Calcium with wet stack collection",
        edit: "In Venturi and mist separator, raise Gas pressure drop by 10 Pa and compare slurry flow and duty.",
        guide: "docs/wet-particulate-collection.md",
        modes: &[
            mode!(
                "Standard",
                "stress-tests/calcium-looping-wet-standard",
                "Treated stack fines are below 5 mg/m³ at actual conditions."
            ),
            mode!(
                "Tight",
                "stress-tests/calcium-looping-wet-tight",
                "Treated stack fines are below 1 mg/m³ at actual conditions."
            ),
        ],
    },
    Example {
        name: "Calcium catch size change",
        edit: "In Catch agglomerator, set the design outlet/inlet count ratio to 75%. Compare rated contact time and bin masses.",
        guide: "docs/solids-size-change.md#native-stress-cases",
        modes: &[
            mode!(
                "Standard",
                "stress-tests/calcium-looping-sized-standard",
                "The solved agglomerate count is 80% of the inlet count."
            ),
            mode!(
                "Tight",
                "stress-tests/calcium-looping-sized-tight",
                "The solved agglomerate count is 70% of the inlet count."
            ),
        ],
    },
    Example {
        name: "Calcium slurry purge",
        edit: "In Purge cake dryer, raise Water evaporation fraction by one percentage point and compare cake water and duty.",
        guide: "docs/slurry-purge-treatment.md",
        modes: &[
            mode!(
                "Standard",
                "stress-tests/calcium-looping-purge-standard",
                "Finished cake contains 13.46 wt% water at 52.29 kW dryer duty."
            ),
            mode!(
                "Tight",
                "stress-tests/calcium-looping-purge-tight",
                "Finished cake contains 2.44 wt% water at 238.89 kW dryer duty."
            ),
        ],
    },
    Example {
        name: "KCl brine crystallizer",
        edit: "In Pre-cooled brine and KCl seeds, set Carrier molar flow to 61 mol/s. Keep composition and temperature fixed. Compare new crystal flow and seed diameter.",
        guide: "docs/solids-size-change.md#binary-kcl-and-water",
        modes: &[mode!(
            "Isothermal seeded precipitation",
            "kcl-brine-crystallizer",
            "About 0.01295 kg/s of new crystals release 2.365 kW. With sized seed growth, diameters grow by about 7.382 µm."
        )],
    },
    Example {
        name: "CO₂ terminal and methanation",
        edit: "In Dispatch routing, raise Fraction to out 1 by one percentage point and compare pipeline delivery and methane product.",
        guide: STRESS_GUIDE,
        modes: &[
            mode!(
                "Export priority",
                "stress-tests/co2-terminal-export",
                "CO₂ pipeline delivery is 16 mol/s. The gas product is 96.801 mol% methane."
            ),
            mode!(
                "Utilization priority",
                "stress-tests/co2-terminal-utilization",
                "CO₂ pipeline delivery is 7 mol/s. The gas product is 99.278 mol% methane."
            ),
        ],
    },
    Example {
        name: "LNG and synthetic methane send-out",
        edit: "In Regasified LNG, raise Molar flow by 1 mol/s and compare delivery rate and pressure loss.",
        guide: STRESS_GUIDE,
        modes: &[
            mode!(
                "Base send-out",
                "stress-tests/lng-sendout-base",
                "Grid delivery is 51.25 mol/s at 97.983 mol% methane."
            ),
            mode!(
                "Peak send-out",
                "stress-tests/lng-sendout-peak",
                "Grid delivery is 121.30 mol/s at 96.509 mol% methane."
            ),
        ],
    },
    Example {
        name: "Flue gas to carbon monoxide",
        edit: "In Wet flue gas, enter 110 mol/s. Scale Hydrogen supply by the same 10% and compare CO production.",
        guide: STRESS_GUIDE,
        modes: &[
            mode!(
                "Dilute feed",
                "stress-tests/flue-carbon-dilute",
                "CO product is 0.670 mol/s at 98.583 mol% CO."
            ),
            mode!(
                "Rich feed",
                "stress-tests/flue-carbon-rich",
                "CO product is 2.907 mol/s at 99.365 mol% CO."
            ),
        ],
    },
    Example {
        name: "LOHC terminal",
        edit: "In Rich-carrier dispatch, raise Fraction to out 1 by one percentage point and compare hydrogen delivery and rich inventory flow.",
        guide: CARRIER_GUIDE,
        modes: &[
            mode!(
                "Unloading",
                "stress-tests/lohc-unloading",
                "Hydrogen pipeline product is 99.933285 mol% hydrogen."
            ),
            mode!(
                "Simultaneous discharge and backloading",
                "stress-tests/lohc-simultaneous",
                "Hydrogen pipeline product is 99.994758 mol% hydrogen."
            ),
        ],
    },
    Example {
        name: "Ammonia terminal",
        edit: "In Liquid export / cracker, raise Fraction to out 1 by one percentage point and compare liquid loading and hydrogen delivery.",
        guide: CARRIER_GUIDE,
        modes: &[
            mode!(
                "Liquid priority",
                "stress-tests/ammonia-liquid-priority",
                "Hydrogen product contains 6.7996 ppm mol ammonia."
            ),
            mode!(
                "Cracker priority",
                "stress-tests/ammonia-cracker-priority",
                "Hydrogen product contains 0.6945 ppm mol ammonia."
            ),
        ],
    },
    Example {
        name: "Pure refrigerant cycle",
        edit: "Change compressor efficiency and compare shaft power, discharge temperature and evaporator duty.",
        guide: "docs/refrigerants-status.md",
        modes: &[
            mode!(
                "Transcritical CO₂ (R744)",
                "r744-refrigeration",
                "Cooling duty is 144.12 kW and compressor power is 93.89 kW."
            ),
            mode!(
                "Ammonia (R717)",
                "r717-refrigeration",
                "Cooling duty is 1096.91 kW and compressor power is 337.64 kW."
            ),
        ],
    },
];

impl Mode {
    pub(super) fn name(&self) -> &'static str {
        self.name
    }

    pub(super) fn project(&self) -> Result<Project, flowsheet_project::ProjectError> {
        Project::from_json(self.json)
    }
}

pub(super) struct ExamplePicker {
    case: usize,
    mode: usize,
    entering: bool,
    pub(super) opener: Option<Id>,
}

impl ExamplePicker {
    pub(super) fn new(opener: Option<Id>) -> Self {
        Self {
            case: 0,
            mode: 0,
            entering: true,
            opener,
        }
    }

    /// Outer option indicates that the picker closed. Inner option is the selection.
    pub(super) fn show(&mut self, ctx: &Context) -> Option<Option<&'static Mode>> {
        let id = Id::unique("open_example");
        let area = Modal::default_area(id)
            .role(Role::Dialog)
            .accessible_name("Open example");
        let dialog = Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 40.0).clamp(180.0, 480.0));
            ui.heading("Open example");
            let entering = !ui.is_sizing_pass() && std::mem::take(&mut self.entering);
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 135.0).max(64.0))
                .show(ui, |ui| {
                    if entering {
                        let trigger = crate::dropdown::trigger_id(ui, "example_case");
                        ui.memory_mut(|mem| mem.request_focus(trigger));
                    }
                    if let Some(case) = crate::dropdown::dropdown(
                        ui, "example_case", "Case", self.case,
                        |index| EXAMPLES[index].name,
                        (0..EXAMPLES.len()).map(|index| (index, None)),
                    ) && self.case != case {
                        self.case = case;
                        self.mode = 0;
                    }
                    let example = &EXAMPLES[self.case];
                    if let Some(mode) = crate::dropdown::dropdown(
                        ui, "example_mode", "Operating mode", self.mode,
                        |index| example.modes[index].name,
                        (0..example.modes.len()).map(|index| (index, None)),
                    ) {
                        self.mode = mode;
                    }
                    ui.strong("First edit to try");
                    ui.label(example.edit);
                    ui.strong("Expected result before edits");
                    ui.label(example.modes[self.mode].expected);
                    ui.hyperlink_to("Read the full evidence", format!(
                        "https://github.com/alexdamps-stack/engineering-property-estimation/blob/main/{}",
                        example.guide,
                    ));
                });
            ui.label("Press F5 to solve. Use Save as to keep your own copy.");
            ui.horizontal(|ui| {
                let open = ui.button("Open selected example");
                if open.clicked() {
                    return Some(Some(&EXAMPLES[self.case].modes[self.mode]));
                }
                ui.button("Cancel").clicked().then_some(None)
            }).inner
        });
        dialog
            .inner
            .or_else(|| dialog.should_close().then_some(None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_cases_are_valid_project_files() {
        let modes = EXAMPLES.iter().flat_map(|example| example.modes);
        assert_eq!(modes.clone().count(), 33);
        for mode in modes {
            let project = mode
                .project()
                .unwrap_or_else(|error| panic!("{}: {error}", mode.name));
            assert!(project.input_issues().is_empty(), "{}", mode.name);
        }
    }
}
