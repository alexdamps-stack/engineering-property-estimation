//! Specification forms of the columns group; owned by the columns work
//! package.

use eframe::egui::{self, ComboBox, FontSelection, RichText, TextWrapMode, Ui, WidgetText};
use engineering_desktop_style::{fields, theme::ValueRole};
use flowsheet_core::units::columns::packing::{
    MAX_RATE_SEGMENTS, PackedCalculation, PackedSectionBasis, PackedSectionSpec, RateBasedSpec,
    StageRounding,
};
use flowsheet_core::units::columns::packing_data::{
    FloodingCorrelation, MassTransferCorrelation, Packing, PackingFamily, PressureDropCorrelation,
    WettingSurface, packing_catalog,
};
use flowsheet_core::units::columns::{
    BottomSpecification, ColumnInternals, ColumnPressureDrop, ComponentTarget, CurveBasis,
    CutPoint, DistillationColumnSpec, DistillationCondenser, DistillationHeightBasis,
    DistillationSizingSpec, DrawRate, FractionatorBottom, FractionatorTop, GapOverlap, GapProduct,
    MAX_COLUMN_PORTS, MAX_COLUMN_STAGES, MAX_DISTILLATION_INTERNAL_STAGES,
    PetroleumFractionatorSpec, PumpAround, PumpAroundCooling, ShortcutColumnSpec,
    ShortcutCondenser, ShortcutReflux, SideStripper, SideStripperBottom, TopSpecification,
};
use flowsheet_core::units::{ColumnSpec, GroupSpec};
use flowsheet_core::{DefaultSpecField, UnitId, UnitSpec};

use crate::app::commands::{ColumnCatalogAction, CommandId};
use crate::editor::{Editor, Selection};
use crate::panels::inspector::{Section, Sections};
use crate::ui_style;

use super::{
    DefaultFields, FieldLookup, choice, count_field, drawn_only_note, note_row, opt_field,
    optional_field, port_counts, section_row, stage_input, stage_input_role, value_field,
};
use crate::symbols::Theme;
use crate::units::{Quantity, UnitDisplay};

const CUT_POINT_CHOICE: usize = 6;
const PACKING: Section = Section::new("packing", "Packing");
const STAGES: Section = Section::new("stages", "Stages");

pub(crate) fn catalog_reason(ed: &Editor, action: ColumnCatalogAction) -> Option<&'static str> {
    let Some(Selection::Unit(id)) = ed.selection.filter(|_| ed.selection_count() == 1) else {
        return Some("Select a single column with an internals section first.");
    };
    let Some(UnitSpec::Columns(spec)) = ed.fs.unit(id).map(|unit| &unit.spec) else {
        return Some("Select a single column with an internals section first.");
    };
    let internals = match spec {
        ColumnSpec::Distillation(s) => &s.internals,
        ColumnSpec::PetroleumFractionator(s) => &s.internals,
        ColumnSpec::Absorber(s) => match &s.calculation {
            PackedCalculation::Equilibrium => &s.internals,
            PackedCalculation::RateBased(rate) => {
                return match action {
                    ColumnCatalogAction::Packing if rate.sieve_tray.is_some() => {
                        Some("Choose packed internals first.")
                    }
                    ColumnCatalogAction::ClearPacking => {
                        Some("Choose an equilibrium packed bed first.")
                    }
                    _ => None,
                };
            }
        },
        ColumnSpec::Shortcut(_) => return Some("Select a column with an internals section first."),
    };
    match (action, internals) {
        (ColumnCatalogAction::Local, _) => None,
        (ColumnCatalogAction::ClearPacking, ColumnInternals::Packed(section)) => section
            .packing
            .is_none()
            .then_some("Choose a packing first."),
        (_, ColumnInternals::Packed(_)) => None,
        _ => Some("Choose packed internals first."),
    }
}

fn catalog_request(id: UnitId) -> egui::Id {
    egui::Id::unique(("column_catalog_request", id))
}

pub(crate) fn open_catalog(
    ed: &Editor,
    ctx: &egui::Context,
    id: UnitId,
    action: ColumnCatalogAction,
) {
    if let Some(unit) = ed.fs.unit(id) {
        PACKING.open_for(ctx, unit.kind);
        ctx.data_mut(|data| data.insert_temp(catalog_request(id), Some(action)));
        ctx.request_repaint();
    }
}

pub(in crate::panels) fn section_list(spec: &ColumnSpec) -> &'static [Section] {
    match spec {
        ColumnSpec::Distillation(_) | ColumnSpec::PetroleumFractionator(_) => &[PACKING, STAGES],
        ColumnSpec::Absorber(_) => &[PACKING],
        ColumnSpec::Shortcut(_) => &[],
    }
}

pub(in crate::panels) fn extra_form(
    ui: &mut Ui,
    sections: &Sections,
    id: UnitId,
    spec: &mut ColumnSpec,
    units: UnitDisplay,
    components: &[String],
) {
    if section_list(spec).contains(&PACKING) {
        sections.show(ui, PACKING, true, |ui| {
            let request = (!ui.is_sizing_pass())
                .then(|| {
                    ui.data_mut(|data| {
                        data.remove_temp::<Option<ColumnCatalogAction>>(catalog_request(id))
                    })
                    .flatten()
                })
                .flatten();
            ui_style::inspector_grid(ui, "column_internals").show(ui, |ui| match spec {
                ColumnSpec::Distillation(s) => internals_form(ui, &mut s.internals, units, request),
                ColumnSpec::PetroleumFractionator(s) => {
                    internals_form(ui, &mut s.internals, units, request)
                }
                ColumnSpec::Absorber(s) => match &mut s.calculation {
                    PackedCalculation::Equilibrium => {
                        internals_form(ui, &mut s.internals, units, request)
                    }
                    PackedCalculation::RateBased(rate) => {
                        rate_based_form(ui, &mut s.internals, rate, units, components, request);
                    }
                },
                ColumnSpec::Shortcut(_) => {}
            });
        });
    }
    if section_list(spec).contains(&STAGES) {
        sections.show(ui, STAGES, true, |ui| {
            ui_style::inspector_grid(ui, "column_stages").show(ui, |ui| match spec {
                ColumnSpec::Distillation(s) => distillation_stages(ui, s, units),
                ColumnSpec::PetroleumFractionator(s) => petroleum_stages(ui, s, units),
                _ => {}
            });
            if let ColumnSpec::Distillation(s) = spec {
                ui.collapsing("Preliminary shell sizing", |ui| {
                    ui_style::inspector_grid(ui, "distillation_sizing")
                        .show(ui, |ui| sizing_form(ui, s, units));
                });
            }
        });
    }
}

fn sizing_form(ui: &mut Ui, s: &mut DistillationColumnSpec, units: UnitDisplay) {
    let tray_basis = DistillationHeightBasis::Trays {
        tray_spacing_m: None,
        overall_tray_efficiency: None,
    };
    match choice(
        ui,
        "Shell sizing",
        usize::from(s.sizing.is_some()),
        &["Off", "FEL estimate"],
    ) {
        Some(0) => s.sizing = None,
        Some(1) if s.sizing.is_none() => {
            s.sizing = Some(Box::new(DistillationSizingSpec {
                allowable_vapor_velocity_m_s: None,
                capacity_fraction: None,
                vapor_area_fraction: None,
                non_contacting_height_m: None,
                height_basis: match s.internals {
                    ColumnInternals::Trays(_) => tray_basis,
                    ColumnInternals::Packed(_) => DistillationHeightBasis::Packed,
                },
            }));
        }
        _ => {}
    }
    let Some(basis) = &mut s.sizing else {
        return;
    };
    opt_field(
        ui,
        "Allowable vapour velocity",
        &mut basis.allowable_vapor_velocity_m_s,
        Quantity::Velocity,
        units,
    );
    opt_field(
        ui,
        "Capacity fraction",
        &mut basis.capacity_fraction,
        Quantity::Fraction,
        units,
    );
    opt_field(
        ui,
        "Vapour area / shell area",
        &mut basis.vapor_area_fraction,
        Quantity::Fraction,
        units,
    );
    opt_field(
        ui,
        "Non-contacting height",
        &mut basis.non_contacting_height_m,
        Quantity::Length,
        units,
    );
    match choice(
        ui,
        "Height basis",
        usize::from(basis.height_basis == DistillationHeightBasis::Packed),
        &["Tray count and spacing", "Resolved packed height"],
    ) {
        Some(0) if basis.height_basis == DistillationHeightBasis::Packed => {
            basis.height_basis = tray_basis;
        }
        Some(1) => basis.height_basis = DistillationHeightBasis::Packed,
        _ => {}
    }
    if let DistillationHeightBasis::Trays {
        tray_spacing_m,
        overall_tray_efficiency,
    } = &mut basis.height_basis
    {
        opt_field(ui, "Tray spacing", tray_spacing_m, Quantity::Length, units);
        opt_field(
            ui,
            "Overall tray efficiency",
            overall_tray_efficiency,
            Quantity::Fraction,
            units,
        );
    }
    note_row(
        ui,
        "Use an allowable velocity based on the selected vapour area and valid at all solved loads.",
    );
}

/// Form of a [`ColumnSpec`]. Feeds and side draws are numbered ports; a
/// connected port cannot be removed (disconnect it first).
pub(super) fn form(ui: &mut Ui, spec: &mut ColumnSpec, u: UnitDisplay, components: &[String]) {
    let kind = spec.kind();
    match spec {
        ColumnSpec::Shortcut(s) => shortcut_form(ui, s, u, components),
        ColumnSpec::Distillation(s) => distillation_form(ui, s, u, components),
        ColumnSpec::PetroleumFractionator(s) => petroleum_form(ui, s, u, components),
        ColumnSpec::Absorber(s) => {
            let rate = match &s.calculation {
                PackedCalculation::Equilibrium => 0,
                PackedCalculation::RateBased(rate) if rate.sieve_tray.is_some() => 2,
                PackedCalculation::RateBased(_) => 1,
            };
            match choice(
                ui,
                "Calculation",
                rate,
                &[
                    "Equilibrium stages",
                    "Rate-based (packed)",
                    "Rate-based sieve trays (experimental)",
                ],
            ) {
                Some(0) => {
                    if let PackedCalculation::RateBased(rate) = &s.calculation
                        && rate.sieve_tray.is_some()
                    {
                        s.internals = ColumnInternals::Trays(rate.segments);
                    }
                    if let (PackedCalculation::RateBased(rate), ColumnInternals::Packed(section)) =
                        (&s.calculation, &mut s.internals)
                    {
                        section.packing = Some(rate.packing);
                    }
                    s.calculation = PackedCalculation::Equilibrium;
                }
                Some(1) => {
                    let mut rate = RateBasedSpec::default();
                    DefaultFields::seed(ui, DefaultSpecField::RateSegments);
                    DefaultFields::seed(ui, DefaultSpecField::InterfacialAreaFactor);
                    if let ColumnInternals::Packed(section) = s.internals
                        && let Some(packing) = section.packing
                    {
                        select_rate_packing(&mut rate, packing);
                    }
                    if !matches!(
                        s.internals,
                        ColumnInternals::Packed(PackedSectionSpec {
                            basis: PackedSectionBasis::PackedHeight { .. },
                            ..
                        })
                    ) {
                        s.internals = ColumnInternals::Packed(PackedSectionSpec::default());
                    }
                    s.calculation = PackedCalculation::RateBased(rate);
                }
                Some(2) => {
                    let segments = match s.internals {
                        ColumnInternals::Trays(count) => count.clamp(1, MAX_RATE_SEGMENTS),
                        ColumnInternals::Packed(_) => {
                            DefaultFields::seed(ui, DefaultSpecField::RateSegments);
                            RateBasedSpec::default().segments
                        }
                    };
                    s.internals = ColumnInternals::Trays(segments);
                    s.calculation = PackedCalculation::RateBased(RateBasedSpec {
                        segments,
                        sieve_tray: Some(Default::default()),
                        ..RateBasedSpec::default()
                    });
                }
                _ => {}
            }
            let pressure_label = match &s.calculation {
                PackedCalculation::RateBased(rate)
                    if rate.sieve_tray.is_some() && rate.couple_pressure_drop =>
                {
                    "Top tray pressure"
                }
                PackedCalculation::RateBased(rate) if rate.couple_pressure_drop => {
                    "Bed top pressure"
                }
                _ => "Column pressure",
            };
            opt_field(
                ui,
                pressure_label,
                &mut s.pressure_pa,
                Quantity::Pressure,
                u,
            );
            note_row(
                ui,
                "Adiabatic contact. Liquid enters stage 1 and gas enters the last stage.",
            );
        }
    }
    drawn_only_note(ui, kind);
}

fn distillation_form(
    ui: &mut Ui,
    s: &mut DistillationColumnSpec,
    units: UnitDisplay,
    components: &[String],
) {
    if port_counts::field(ui, "Feeds", &mut s.feeds, 1..=MAX_COLUMN_PORTS) {
        s.feed_stages.truncate(usize::from(s.feeds));
    }
    if port_counts::field(
        ui,
        "Liquid side draws",
        &mut s.side_draws,
        0..=MAX_COLUMN_PORTS,
    ) {
        s.liquid_draws.truncate(usize::from(s.side_draws));
    }

    if port_counts::field(
        ui,
        "Vapor side draws",
        &mut s.vapor_side_draws,
        0..=MAX_COLUMN_PORTS,
    ) {
        s.vapor_draws.truncate(usize::from(s.vapor_side_draws));
    }

    condenser_form(ui, &mut s.condenser, units);
    pressure_form(
        ui,
        &mut s.pressure_pa,
        &mut s.condenser_pressure_drop_pa,
        &mut s.pressure_drop,
        units,
    );
    top_form(ui, &mut s.top, units, components);
    bottom_form(ui, &mut s.bottom, units, components);
    if s.specifications_duplicate_product_split() {
        let bottom = if matches!(s.bottom, BottomSpecification::BottomsRate(_)) {
            "Bottoms rate"
        } else {
            "Distillate to feed"
        };
        ui.label("");
        ui.colored_label(
            Theme::for_ui(ui).error,
            format!("Distillate rate and {bottom} both fix the product split. Choose Reflux ratio for the top specification, or Reboiler duty or Boilup ratio for the bottom specification."),
        );
        ui.end_row();
    } else {
        note_row(
            ui,
            "Choose one top and one bottom specification that control different quantities. For example, pair Reflux ratio with Distillate to feed.",
        );
    }
    note_row(
        ui,
        "Stage 1 is the condenser. The last stage is the partial reboiler. \
         Specifications other than flows and the reflux ratio are met by iteration.",
    );
}

fn distillation_stages(ui: &mut Ui, s: &mut DistillationColumnSpec, units: UnitDisplay) {
    let total = s.total_stages();
    if let Err(reason) = &total {
        note_row(
            ui,
            &format!("Stage ranges are unavailable. Review the column internals ({reason})."),
        );
    }
    let total = total.ok();
    for i in 0..usize::from(s.feeds.min(MAX_COLUMN_PORTS)) {
        let mut stage = s.feed_stages.get(i).copied().unwrap_or(2);
        if distillation_stage_field(
            ui,
            &format!("Feed {} stage", i + 1),
            &mut stage,
            total,
            feed_stage_role(ui, &s.feed_stages, i),
        ) {
            set_feed_stage(ui, &mut s.feed_stages, i, stage);
        }
    }
    for i in 0..usize::from(s.side_draws.min(MAX_COLUMN_PORTS)) {
        let original = s.liquid_draws.get(i).copied().unwrap_or_default();
        let mut draw = original;
        distillation_stage_field(
            ui,
            &format!("Draw {} stage", i + 1),
            &mut draw.stage,
            total.map(|last| last - 1),
            ValueRole::Specified,
        );
        ui.push_id(("liquid side draw", i), |ui| {
            opt_field(
                ui,
                &format!("Draw {} molar flow", i + 1),
                &mut draw.molar_flow_mol_s,
                Quantity::MolarFlow,
                units,
            );
        });
        if draw != original {
            s.liquid_draws
                .resize(s.liquid_draws.len().max(i + 1), Default::default());
            s.liquid_draws[i] = draw;
        }
    }
    for i in 0..usize::from(s.vapor_side_draws.min(MAX_COLUMN_PORTS)) {
        let original = s.vapor_draws.get(i).copied().unwrap_or_default();
        let mut draw = original;
        distillation_stage_field(
            ui,
            &format!("Vapor draw {} stage", i + 1),
            &mut draw.stage,
            total.map(|last| last - 1),
            ValueRole::Specified,
        );
        ui.push_id(("vapor side draw", i), |ui| {
            opt_field(
                ui,
                &format!("Vapor draw {} molar flow", i + 1),
                &mut draw.molar_flow_mol_s,
                Quantity::MolarFlow,
                units,
            );
        });
        if draw != original {
            s.vapor_draws
                .resize(s.vapor_draws.len().max(i + 1), Default::default());
            s.vapor_draws[i] = draw;
        }
    }
}

fn feed_stage_role(ui: &Ui, stages: &[u16], index: usize) -> ValueRole {
    if index >= stages.len() {
        ValueRole::Default
    } else {
        DefaultFields::role(ui, Some(DefaultSpecField::ColumnFeedStage(index as u16)))
    }
}

fn set_feed_stage(ui: &Ui, stages: &mut Vec<u16>, index: usize, stage: u16) {
    if index >= stages.len() {
        for i in stages.len()..index {
            DefaultFields::seed(ui, DefaultSpecField::ColumnFeedStage(i as u16));
        }
        stages.resize(index + 1, 2);
    }
    stages[index] = stage;
    DefaultFields::specified(ui, Some(DefaultSpecField::ColumnFeedStage(index as u16)));
}

fn distillation_stage_field(
    ui: &mut Ui,
    label: &str,
    stage: &mut u16,
    last: Option<u16>,
    role: ValueRole,
) -> bool {
    let (changed, invalid_draft) = stage_input_role(
        ui,
        label,
        stage,
        2..=last.unwrap_or(MAX_DISTILLATION_INTERNAL_STAGES + 2),
        Some(role),
    );
    if let Some(last) = last {
        let range = if last == 2 {
            "stage 2 only".to_owned()
        } else {
            format!("stages 2–{last}")
        };
        if !(2..=last).contains(stage) {
            ui.label("");
            ui.colored_label(
                Theme::for_ui(ui).error,
                format!("{label} is {stage}. Use {range}."),
            );
            ui.end_row();
        } else if !invalid_draft {
            note_row(ui, &format!("Allowed {range}."));
        }
    }
    changed
}

/// Petroleum fractionator (#190): the rigorous column with pseudo-component
/// feeds, side products by molar or standard liquid volume flow, and a
/// reboiler or stripping steam.
fn petroleum_form(
    ui: &mut Ui,
    s: &mut PetroleumFractionatorSpec,
    units: UnitDisplay,
    components: &[String],
) {
    if port_counts::field(ui, "Feeds", &mut s.feeds, 1..=MAX_COLUMN_PORTS) {
        s.feed_stages.truncate(usize::from(s.feeds));
    }
    if port_counts::field(ui, "Side products", &mut s.side_draws, 0..=MAX_COLUMN_PORTS) {
        s.products.truncate(usize::from(s.side_draws));
        s.side_strippers.truncate(usize::from(s.side_draws));
    }
    ui.label("Product curve basis");
    ui.checkbox(
        &mut s.include_light_ends,
        "Include ethane and propane in TBP",
    );
    ui.end_row();
    if s.include_light_ends {
        note_row(
            ui,
            "Uses saturated liquid equivalents at 60 °F. D86 is unavailable on this basis.",
        );
    }
    condenser_form(ui, &mut s.condenser, units);
    pressure_form(
        ui,
        &mut s.pressure_pa,
        &mut s.condenser_pressure_drop_pa,
        &mut s.pressure_drop,
        units,
    );
    let top = match &s.top {
        FractionatorTop::Column(top) => Some(top),
        FractionatorTop::DistillateCutPoint(_) => None,
    };
    if let Some(picked) = top_choice(ui, top, true) {
        s.top = if picked == CUT_POINT_CHOICE {
            FractionatorTop::DistillateCutPoint(CutPoint::default())
        } else {
            new_top_spec(picked).into()
        };
    }
    match &mut s.top {
        FractionatorTop::Column(top) => top_fields(ui, top, units, components),
        FractionatorTop::DistillateCutPoint(cut) => {
            cut_point_form(ui, "Distillate", "reflux flow estimate", cut, units);
            if matches!(
                s.condenser,
                DistillationCondenser::PartialVaporLiquid { .. }
            ) {
                note_row(
                    ui,
                    "The cut point uses the combined vapor and liquid distillate.",
                );
            }
        }
    }
    let steam = s.steam() as usize;
    match choice(
        ui,
        "Bottom",
        steam,
        &["Reboiler", "Stripping steam (no reboiler)"],
    ) {
        Some(0) if steam != 0 => s.bottom = FractionatorBottom::default(),
        Some(1) if steam != 1 => s.bottom = FractionatorBottom::StrippingSteam,
        _ => {}
    }
    if s.steam() {
        note_row(
            ui,
            "Steam enters the adiabatic bottom stage; the top specification is the only one.",
        );
    } else {
        let bottom = match &s.bottom {
            FractionatorBottom::Reboiler(bottom) => Some(bottom),
            _ => None,
        };
        if let Some(picked) = bottom_choice(ui, bottom, true) {
            s.bottom = if picked == CUT_POINT_CHOICE {
                FractionatorBottom::ReboilerCutPoint(CutPoint::default())
            } else {
                FractionatorBottom::Reboiler(new_bottom_spec(picked))
            };
        }
        match &mut s.bottom {
            FractionatorBottom::Reboiler(bottom) => bottom_fields(ui, bottom, units, components),
            FractionatorBottom::ReboilerCutPoint(cut) => {
                let flow = if matches!(
                    s.top,
                    FractionatorTop::Column(TopSpecification::DistillateRate(_))
                ) {
                    "reflux flow estimate"
                } else {
                    "flow estimate"
                };
                cut_point_form(ui, "Bottoms", flow, cut, units);
            }
            FractionatorBottom::StrippingSteam => unreachable!("reboiled bottom"),
        }
    }
    note_row(
        ui,
        "Stage 1 is the condenser and the last stage the reboiler or steam-stripped bottom tray. \
         Feeds must carry characterised pseudo-components. Pump-arounds and side strippers \
         are solved with the column.",
    );
}

fn petroleum_stages(ui: &mut Ui, s: &mut PetroleumFractionatorSpec, units: UnitDisplay) {
    let stage_range = 2..=MAX_DISTILLATION_INTERNAL_STAGES + 2;
    for i in 0..usize::from(s.feeds.min(MAX_COLUMN_PORTS)) {
        let mut stage = s.feed_stages.get(i).copied().unwrap_or(2);
        if stage_input_role(
            ui,
            &format!("Feed {} stage", i + 1),
            &mut stage,
            stage_range.clone(),
            Some(feed_stage_role(ui, &s.feed_stages, i)),
        )
        .0
        {
            set_feed_stage(ui, &mut s.feed_stages, i, stage);
        }
    }
    for i in 0..usize::from(s.side_draws.min(MAX_COLUMN_PORTS)) {
        let original = s.products.get(i).copied().unwrap_or_default();
        let mut product = original;
        stage_input(
            ui,
            &format!("Product {} stage", i + 1),
            &mut product.stage,
            stage_range.clone(),
        );
        ui.push_id(("side product", i), |ui| {
            let basis = match product.rate {
                DrawRate::Molar(_) => 0,
                DrawRate::StandardLiquidVolume(_) => 1,
                DrawRate::CutPoint(_) => 2,
                DrawRate::GapOverlap(_) => 3,
            };
            match choice(
                ui,
                &format!("Product {} basis", i + 1),
                basis,
                &[
                    "Molar flow",
                    "Standard liquid volume (60 °F)",
                    "Cut point (TBP / D86)",
                    "5–95% gap / overlap (TBP / D86)",
                ],
            ) {
                Some(0) => product.rate = DrawRate::Molar(None),
                Some(1) => product.rate = DrawRate::StandardLiquidVolume(None),
                Some(2) => product.rate = DrawRate::CutPoint(CutPoint::default()),
                Some(_) => product.rate = DrawRate::GapOverlap(GapOverlap::default()),
                None => {}
            }
            match &mut product.rate {
                DrawRate::Molar(v) => opt_field(
                    ui,
                    &format!("Product {} molar flow", i + 1),
                    v,
                    Quantity::MolarFlow,
                    units,
                ),
                DrawRate::StandardLiquidVolume(v) => opt_field(
                    ui,
                    &format!("Product {} volume flow", i + 1),
                    v,
                    Quantity::VolumeFlow,
                    units,
                ),
                DrawRate::CutPoint(cut) => cut_point_form(
                    ui,
                    &format!("Product {}", i + 1),
                    "flow estimate",
                    cut,
                    units,
                ),
                DrawRate::GapOverlap(gap) => gap_overlap_form(ui, s.side_draws, i, gap, units),
            }
        });
        if product != original {
            s.products
                .resize(s.products.len().max(i + 1), Default::default());
            s.products[i] = product;
        }
    }
    pump_around_form(ui, s, units, stage_range.clone());
    side_stripper_form(ui, s, units, stage_range);
}

/// Pump-arounds of the petroleum fractionator (#190): each has a
/// `pump-around duty k` energy outlet.
fn pump_around_form(
    ui: &mut Ui,
    s: &mut PetroleumFractionatorSpec,
    units: UnitDisplay,
    stage_range: std::ops::RangeInclusive<u16>,
) {
    let mut count = u16::try_from(s.pump_arounds.len()).unwrap_or(MAX_COLUMN_PORTS);
    if port_counts::field(ui, "Pump-arounds", &mut count, 0..=MAX_COLUMN_PORTS) {
        s.pump_arounds
            .resize(usize::from(count), PumpAround::default());
    }
    for (i, pump) in s.pump_arounds.iter_mut().enumerate() {
        let n = i + 1;
        {
            stage_input(
                ui,
                &format!("Pump-around {n} draw stage"),
                &mut pump.draw_stage,
                stage_range.clone(),
            );
            stage_input(
                ui,
                &format!("Pump-around {n} return stage"),
                &mut pump.return_stage,
                stage_range.clone(),
            );
            opt_field(
                ui,
                &format!("Pump-around {n} molar flow"),
                &mut pump.molar_flow_mol_s,
                Quantity::MolarFlow,
                units,
            );
            let duty = matches!(pump.cooling, PumpAroundCooling::Duty(_)) as usize;
            match choice(
                ui,
                &format!("Pump-around {n} cooling"),
                duty,
                &["Return temperature", "Duty removed"],
            ) {
                Some(0) if duty != 0 => pump.cooling = PumpAroundCooling::ReturnTemperature(None),
                Some(1) if duty != 1 => pump.cooling = PumpAroundCooling::Duty(None),
                _ => {}
            }
            match &mut pump.cooling {
                PumpAroundCooling::ReturnTemperature(t) => opt_field(
                    ui,
                    &format!("Pump-around {n} return temperature"),
                    t,
                    Quantity::Temperature,
                    units,
                ),
                PumpAroundCooling::Duty(q) => opt_field(
                    ui,
                    &format!("Pump-around {n} duty (removed)"),
                    q,
                    Quantity::Duty,
                    units,
                ),
            }
        }
    }
}

/// Side strippers of the petroleum fractionator (#190): each takes one side
/// product's draw, returns its vapor and delivers its bottoms on the
/// product's port, with a `stripper steam k` inlet or a `stripper reboiler
/// duty k` energy inlet.
fn side_stripper_form(
    ui: &mut Ui,
    s: &mut PetroleumFractionatorSpec,
    units: UnitDisplay,
    stage_range: std::ops::RangeInclusive<u16>,
) {
    let mut count = u16::try_from(s.side_strippers.len()).unwrap_or(MAX_COLUMN_PORTS);
    if port_counts::field(ui, "Side strippers", &mut count, 0..=s.side_draws) {
        let next = s.side_strippers.len();
        s.side_strippers
            .resize(usize::from(count), SideStripper::default());
        for (i, stripper) in s.side_strippers.iter_mut().enumerate().skip(next) {
            stripper.product = u16::try_from(i + 1).unwrap_or(1);
        }
    }
    if s.side_strippers.is_empty() {
        return;
    }
    note_row(
        ui,
        "A stripped product is the stripper's bottoms at the product's flow; the stripper runs \
         at its draw-stage pressure and returns its top vapor to the return stage.",
    );
    for (i, stripper) in s.side_strippers.iter_mut().enumerate() {
        let n = i + 1;
        {
            count_field(
                ui,
                &format!("Stripper {n} product"),
                &mut stripper.product,
                1..=s.side_draws.max(1),
            );
            count_field(
                ui,
                &format!("Stripper {n} stages"),
                &mut stripper.stages,
                1..=MAX_COLUMN_STAGES,
            );
            stage_input(
                ui,
                &format!("Stripper {n} vapor return stage"),
                &mut stripper.return_stage,
                stage_range.clone(),
            );
            let current = match stripper.bottom {
                SideStripperBottom::Steam => 0,
                SideStripperBottom::ReboilerDuty(_) => 1,
                SideStripperBottom::BoilupRatio(_) => 2,
            };
            match choice(
                ui,
                &format!("Stripper {n} stripping"),
                current,
                &["Steam", "Reboiler (duty)", "Reboiler (boilup ratio)"],
            ) {
                Some(0) if current != 0 => stripper.bottom = SideStripperBottom::Steam,
                Some(1) if current != 1 => stripper.bottom = SideStripperBottom::ReboilerDuty(None),
                Some(2) if current != 2 => stripper.bottom = SideStripperBottom::BoilupRatio(None),
                _ => {}
            }
            match &mut stripper.bottom {
                SideStripperBottom::Steam => {}
                SideStripperBottom::ReboilerDuty(q) => opt_field(
                    ui,
                    &format!("Stripper {n} reboiler duty"),
                    q,
                    Quantity::Duty,
                    units,
                ),
                SideStripperBottom::BoilupRatio(r) => opt_field(
                    ui,
                    &format!("Stripper {n} boilup ratio"),
                    r,
                    Quantity::Factor,
                    units,
                ),
            }
        }
    }
}

/// Cut-point specification of a product: TBP or ASTM D86 temperature
/// at a liquid volume percent, with an optional starting molar flow.
fn cut_point_form(
    ui: &mut Ui,
    product: &str,
    estimate: &str,
    cut: &mut CutPoint,
    units: UnitDisplay,
) {
    let current = (cut.basis == CurveBasis::AstmD86) as usize;
    match choice(
        ui,
        &format!("{product} curve"),
        current,
        &["TBP", "ASTM D86 (from TBP)"],
    ) {
        Some(0) => cut.basis = CurveBasis::Tbp,
        Some(_) => {
            cut.basis = CurveBasis::AstmD86;
            cut.volume_percent = cut.volume_percent.min(95.0);
        }
        None => {}
    }
    let max = if cut.basis == CurveBasis::Tbp {
        100.0
    } else {
        95.0
    };
    let label = ui.label(format!("{product} volume distilled"));
    fields::field(ui, ValueRole::Specified, |ui| {
        ui.add(
            crate::units::decimal_drag(ui, &mut cut.volume_percent)
                .range(0.0..=max)
                .clamp_existing_to_range(false)
                .speed(0.5)
                .max_decimals(3)
                .suffix(" vol%"),
        )
    })
    .labelled_by(label.id);
    ui.end_row();
    opt_field(
        ui,
        &format!("{product} cut-point temperature"),
        &mut cut.temperature_k,
        Quantity::Temperature,
        units,
    );
    let label = format!("{product} {estimate}");
    let caption = ui.label(&label);
    ui.horizontal(|ui| match &mut cut.estimate_mol_s {
        Some(v) => {
            let mut shown = units.si_to_display(Quantity::MolarFlow, *v);
            if fields::field(ui, ValueRole::Specified, |ui| {
                ui.add(
                    crate::units::decimal_drag(ui, &mut shown)
                        .range(0.0..=f64::MAX)
                        .clamp_existing_to_range(false)
                        .speed(units.drag_speed(Quantity::MolarFlow))
                        .suffix(format!(" {}", units.symbol(Quantity::MolarFlow))),
                )
            })
            .labelled_by(caption.id)
            .changed()
            {
                *v = units.display_to_si(Quantity::MolarFlow, shown);
            }
            if ui
                .small_button("×")
                .accessible_name(super::field_action_name("Clear", &label))
                .on_hover_text("Use the default")
                .clicked()
            {
                cut.estimate_mol_s = None;
            }
        }
        None => {
            let button = fields::field(ui, ValueRole::Default, |ui| {
                ui.small_button(RichText::new("automatic").italics())
            });
            fields::default_tag(ui);
            if button
                .accessible_name(super::field_action_name("Enter", &label))
                .clicked()
            {
                cut.estimate_mol_s = Some(1.0);
            }
        }
    });
    ui.end_row();
    note_row(
        ui,
        "The solver adjusts the indicated molar flow until the curve meets the cut point. \
         On the pseudo-component basis, D86 is converted from TBP through 95 vol%.",
    );
}

fn gap_overlap_form(
    ui: &mut Ui,
    side_draws: u16,
    draw: usize,
    gap: &mut GapOverlap,
    units: UnitDisplay,
) {
    let product = format!("Product {}", draw + 1);
    let current = (gap.basis == CurveBasis::AstmD86) as usize;
    if let Some(basis) = choice(
        ui,
        &format!("{product} curve"),
        current,
        &["TBP", "ASTM D86 (from TBP)"],
    ) {
        gap.basis = [CurveBasis::Tbp, CurveBasis::AstmD86][basis];
    }
    let comparison = ui.label(format!("{product} comparison product"));
    let selected = match gap.other_product {
        GapProduct::Distillate => "Total distillate".to_owned(),
        GapProduct::Bottoms => "Bottoms".to_owned(),
        GapProduct::SideDraw(k) => format!("Side draw {k}"),
    };
    ComboBox::from_id_salt("gap comparison product")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut gap.other_product,
                GapProduct::Distillate,
                "Total distillate",
            );
            ui.selectable_value(&mut gap.other_product, GapProduct::Bottoms, "Bottoms");
            for k in 1..=side_draws.min(MAX_COLUMN_PORTS) {
                if usize::from(k) != draw + 1 {
                    ui.selectable_value(
                        &mut gap.other_product,
                        GapProduct::SideDraw(k),
                        format!("Side draw {k}"),
                    );
                }
            }
        })
        .response
        .labelled_by(comparison.id);
    ui.end_row();
    opt_field(
        ui,
        &format!("{product} gap / overlap"),
        &mut gap.difference_k,
        Quantity::TemperatureDifference,
        units,
    );
    optional_field(
        ui,
        &format!("{product} flow estimate"),
        &mut gap.estimate_mol_s,
        Quantity::MolarFlow,
        units,
        false,
    );
    note_row(
        ui,
        "Enter the heavier product’s 5 vol% temperature minus the lighter product’s 95 vol% temperature. \
         Order follows draw stage. Negative values specify an overlap.",
    );
}

fn condenser_form(ui: &mut Ui, condenser: &mut DistillationCondenser, units: UnitDisplay) {
    let current = match *condenser {
        DistillationCondenser::Total => 0,
        DistillationCondenser::PartialVapor => 1,
        DistillationCondenser::PartialVaporLiquid { .. } => 2,
    };
    match choice(
        ui,
        "Condenser",
        current,
        &["Total", "Partial (vapor)", "Partial (vapor and liquid)"],
    ) {
        Some(0) => *condenser = DistillationCondenser::Total,
        Some(1) => *condenser = DistillationCondenser::PartialVapor,
        Some(_) if current != 2 => {
            *condenser = DistillationCondenser::PartialVaporLiquid {
                liquid_distillate_mol_s: None,
            }
        }
        _ => {}
    }
    if let DistillationCondenser::PartialVaporLiquid {
        liquid_distillate_mol_s,
    } = condenser
    {
        opt_field(
            ui,
            "Liquid distillate",
            liquid_distillate_mol_s,
            Quantity::MolarFlow,
            units,
        );
    }
}

fn pressure_form(
    ui: &mut Ui,
    pressure_pa: &mut Option<f64>,
    condenser_drop_pa: &mut f64,
    pressure_drop: &mut ColumnPressureDrop,
    units: UnitDisplay,
) {
    opt_field(
        ui,
        "Condenser pressure",
        pressure_pa,
        Quantity::Pressure,
        units,
    );
    value_field(
        ui,
        "Condenser pressure drop",
        condenser_drop_pa,
        Quantity::PressureDrop,
        units,
    );
    let current = matches!(pressure_drop, ColumnPressureDrop::Column(_)) as usize;
    match choice(
        ui,
        "Stage pressure drop",
        current,
        &["Per stage", "Whole column"],
    ) {
        Some(0) if current != 0 => {
            *pressure_drop = ColumnPressureDrop::PerStage(0.0);
            DefaultFields::seed(ui, DefaultSpecField::StagePressureDrop);
        }
        Some(1) if current != 1 => {
            *pressure_drop = ColumnPressureDrop::Column(0.0);
            DefaultFields::seed(ui, DefaultSpecField::StagePressureDrop);
        }
        _ => {}
    }
    let (label, drop) = match pressure_drop {
        ColumnPressureDrop::PerStage(drop) => ("Drop per stage", drop),
        ColumnPressureDrop::Column(drop) => ("Drop first tray to reboiler", drop),
    };
    value_field(ui, label, drop, Quantity::PressureDrop, units);
}

fn target_form(
    ui: &mut Ui,
    label: &str,
    target: &mut ComponentTarget,
    units: UnitDisplay,
    components: &[String],
) {
    key_field(
        ui,
        &format!("{label} component"),
        &mut target.component,
        components,
    );
    opt_field(ui, label, &mut target.value, Quantity::Fraction, units);
}

fn top_form(ui: &mut Ui, top: &mut TopSpecification, u: UnitDisplay, components: &[String]) {
    if let Some(picked) = top_choice(ui, Some(top), false) {
        *top = new_top_spec(picked);
    }
    top_fields(ui, top, u, components);
}

fn top_choice(ui: &mut Ui, top: Option<&TopSpecification>, petroleum: bool) -> Option<usize> {
    use TopSpecification as T;
    let current = match top {
        Some(T::RefluxRatio(_)) => 0,
        Some(T::RefluxRate(_)) => 1,
        Some(T::DistillateRate(_)) => 2,
        Some(T::CondenserDuty(_)) => 3,
        Some(T::DistillatePurity(_)) => 4,
        Some(T::DistillateRecovery(_)) => 5,
        None => CUT_POINT_CHOICE,
    };
    let labels = [
        "Reflux ratio",
        "Reflux rate",
        "Distillate rate",
        "Condenser duty",
        "Distillate purity",
        "Distillate recovery",
        "Distillate cut point (TBP / D86)",
    ];
    choice(
        ui,
        "Top specification",
        current,
        &labels[..CUT_POINT_CHOICE + usize::from(petroleum)],
    )
    .filter(|&picked| picked != current)
}

fn new_top_spec(picked: usize) -> TopSpecification {
    use TopSpecification as T;
    match picked {
        0 => T::RefluxRatio(None),
        1 => T::RefluxRate(None),
        2 => T::DistillateRate(None),
        3 => T::CondenserDuty(None),
        4 => T::DistillatePurity(Default::default()),
        5 => T::DistillateRecovery(Default::default()),
        _ => unreachable!("conventional top specification"),
    }
}

fn top_fields(ui: &mut Ui, top: &mut TopSpecification, u: UnitDisplay, components: &[String]) {
    use TopSpecification as T;
    match top {
        T::RefluxRatio(v) => opt_field(ui, "Reflux ratio L/D", v, Quantity::Factor, u),
        T::RefluxRate(v) => opt_field(ui, "Reflux molar flow", v, Quantity::MolarFlow, u),
        T::DistillateRate(v) => opt_field(ui, "Distillate molar flow", v, Quantity::MolarFlow, u),
        T::CondenserDuty(v) => opt_field(ui, "Condenser duty (removed)", v, Quantity::Duty, u),
        T::DistillatePurity(t) => target_form(ui, "Distillate mole fraction", t, u, components),
        T::DistillateRecovery(t) => target_form(ui, "Recovery to distillate", t, u, components),
    }
}

fn bottom_form(
    ui: &mut Ui,
    bottom: &mut BottomSpecification,
    u: UnitDisplay,
    components: &[String],
) {
    if let Some(picked) = bottom_choice(ui, Some(bottom), false) {
        *bottom = new_bottom_spec(picked);
    }
    bottom_fields(ui, bottom, u, components);
}

fn bottom_choice(
    ui: &mut Ui,
    bottom: Option<&BottomSpecification>,
    petroleum: bool,
) -> Option<usize> {
    use BottomSpecification as B;
    let current = match bottom {
        Some(B::DistillateFraction(_)) => 0,
        Some(B::BottomsRate(_)) => 1,
        Some(B::ReboilerDuty(_)) => 2,
        Some(B::BoilupRatio(_)) => 3,
        Some(B::BottomsPurity(_)) => 4,
        Some(B::BottomsRecovery(_)) => 5,
        None => CUT_POINT_CHOICE,
    };
    let labels = [
        "Distillate to feed",
        "Bottoms rate",
        "Reboiler duty",
        "Boilup ratio",
        "Bottoms purity",
        "Bottoms recovery",
        "Bottoms cut point (TBP / D86)",
    ];
    choice(
        ui,
        "Bottom specification",
        current,
        &labels[..CUT_POINT_CHOICE + usize::from(petroleum)],
    )
    .filter(|&picked| picked != current)
}

fn new_bottom_spec(picked: usize) -> BottomSpecification {
    use BottomSpecification as B;
    match picked {
        0 => B::DistillateFraction(None),
        1 => B::BottomsRate(None),
        2 => B::ReboilerDuty(None),
        3 => B::BoilupRatio(None),
        4 => B::BottomsPurity(Default::default()),
        5 => B::BottomsRecovery(Default::default()),
        _ => unreachable!("conventional bottom specification"),
    }
}

fn bottom_fields(
    ui: &mut Ui,
    bottom: &mut BottomSpecification,
    u: UnitDisplay,
    components: &[String],
) {
    use BottomSpecification as B;
    match bottom {
        B::DistillateFraction(v) => opt_field(ui, "Feed to distillate", v, Quantity::Fraction, u),
        B::BottomsRate(v) => opt_field(ui, "Bottoms molar flow", v, Quantity::MolarFlow, u),
        B::ReboilerDuty(v) => opt_field(ui, "Reboiler duty (supplied)", v, Quantity::Duty, u),
        B::BoilupRatio(v) => opt_field(ui, "Boilup ratio V/B", v, Quantity::Factor, u),
        B::BottomsPurity(t) => target_form(ui, "Bottoms mole fraction", t, u, components),
        B::BottomsRecovery(t) => target_form(ui, "Recovery to bottoms", t, u, components),
    }
}

fn internals_form(
    ui: &mut Ui,
    internals: &mut ColumnInternals,
    units: UnitDisplay,
    request: Option<ColumnCatalogAction>,
) {
    let packed = matches!(*internals, ColumnInternals::Packed(_)) as usize;
    match choice(
        ui,
        "Internals",
        packed,
        &["Ideal trays", "Packed bed (HETP)"],
    ) {
        Some(0) => {
            *internals = ColumnInternals::Trays(5);
            DefaultFields::seed(ui, DefaultSpecField::InternalTrays);
        }
        Some(_) => *internals = ColumnInternals::Packed(PackedSectionSpec::default()),
        None => {}
    }
    match internals {
        ColumnInternals::Trays(count) => {
            count_field(ui, "Internal trays", count, 1..=MAX_COLUMN_STAGES);
        }
        ColumnInternals::Packed(spec) => packed_form(ui, spec, units, request),
    }
    super::column_reference_catalog::browse(
        ui,
        !matches!(internals, ColumnInternals::Packed(_)),
        request == Some(ColumnCatalogAction::Local),
    );
}

fn packed_form(
    ui: &mut Ui,
    spec: &mut PackedSectionSpec,
    units: UnitDisplay,
    request: Option<ColumnCatalogAction>,
) {
    packing_chooser(ui, &mut spec.packing, true, units, request);
    opt_field(ui, "HETP", &mut spec.hetp_m, Quantity::Length, units);
    let stages = matches!(spec.basis, PackedSectionBasis::TheoreticalStages(_)) as usize;
    match choice(
        ui,
        "Packing basis",
        stages,
        &["Height", "Theoretical stages"],
    ) {
        Some(0) => spec.basis = PackedSectionBasis::default(),
        Some(_) => spec.basis = PackedSectionBasis::TheoreticalStages(5),
        None => {}
    }
    match &mut spec.basis {
        PackedSectionBasis::TheoreticalStages(count) => {
            count_field(ui, "Packed stages", count, 1..=MAX_COLUMN_STAGES);
        }
        PackedSectionBasis::PackedHeight { height_m, rounding } => {
            opt_field(ui, "Packed height", height_m, Quantity::Length, units);
            let choices = [
                StageRounding::Nearest,
                StageRounding::Down,
                StageRounding::Up,
            ];
            let current = choices
                .iter()
                .position(|value| value == rounding)
                .expect("known rounding rule");
            if let Some(index) = choice(ui, "Stage rounding", current, &["Nearest", "Down", "Up"]) {
                *rounding = choices[index];
            }
        }
    }
}

enum RateSection {
    Geometry,
    Methods,
    Operating,
}

impl RateSection {
    fn heading(self, ui: &mut Ui) {
        let theme = Theme::for_ui(ui);
        let (label, ink) = match self {
            Self::Geometry => ("Geometry and internals", theme.numeric_ink),
            Self::Methods => ("Calculation methods", theme.method_ink),
            Self::Operating => ("Operating limits and transport", theme.operating_ink),
        };
        section_row(ui, label, ink);
    }
}

fn required_positive_input(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    q: Quantity,
    units: UnitDisplay,
) {
    let caption = super::quantity_edit::caption(ui, label);
    ui.horizontal(|ui| {
        let mut reading = (*value > 0.0 && value.is_finite()).then_some(*value);
        let role = if reading.is_some() {
            ValueRole::Specified
        } else {
            ValueRole::Required
        };
        let response = super::quantity_edit::input_role(
            ui,
            caption.id,
            &mut reading,
            q,
            units,
            f64::NAN,
            (false, role),
        )
        .0;
        if let Some(reading) = reading {
            *value = reading;
        }
        FieldLookup::record(ui, label, &response);
    });
    ui.end_row();
}

/// Rate-based absorber and stripper inputs for packed sections or sieve trays.
fn rate_based_form(
    ui: &mut Ui,
    internals: &mut ColumnInternals,
    rate: &mut RateBasedSpec,
    units: UnitDisplay,
    components: &[String],
    request: Option<ColumnCatalogAction>,
) {
    RateSection::Geometry.heading(ui);
    if let Some(tray) = &mut rate.sieve_tray {
        opt_field(
            ui,
            "Column diameter",
            &mut rate.diameter_m,
            Quantity::Length,
            units,
        );
        count_field(ui, "Sieve trays", &mut rate.segments, 1..=MAX_RATE_SEGMENTS);
        *internals = ColumnInternals::Trays(rate.segments);
        let g = &mut tray.geometry;
        for (label, value, quantity) in [
            (
                "Active bubbling area",
                &mut g.bubbling_area_m2,
                Quantity::Area,
            ),
            (
                "Hole area fraction",
                &mut g.hole_area_fraction,
                Quantity::Fraction,
            ),
            ("Hole pitch", &mut g.hole_pitch_m, Quantity::Length),
            ("Weir length", &mut g.weir_length_m, Quantity::Length),
            ("Weir height", &mut g.weir_height_m, Quantity::Length),
            (
                "Dry deck discharge coefficient",
                &mut g.discharge_coefficient,
                Quantity::Factor,
            ),
            ("Tray spacing", &mut tray.spacing_m, Quantity::Length),
        ] {
            required_positive_input(ui, label, value, quantity, units);
        }
        RateSection::Methods.heading(ui);
        if let Some(index) = choice(
            ui,
            "Pressure profile",
            usize::from(rate.couple_pressure_drop),
            &["Fixed column pressure", "Coupled tray pressure drop"],
        ) {
            rate.couple_pressure_drop = index == 1;
        }
        note_row(
            ui,
            "Experimental single-pass trays. Pressure drop covers the deck and liquid head.",
        );
        RateSection::Operating.heading(ui);
        for (label, value, quantity) in [
            (
                "Relative froth density",
                &mut tray.relative_froth_density,
                Quantity::Fraction,
            ),
            (
                "Liquid residence time",
                &mut tray.liquid_residence_s,
                Quantity::Time,
            ),
            (
                "Minimum active-area vapor velocity",
                &mut tray.minimum_vapor_velocity_m_s,
                Quantity::Velocity,
            ),
            (
                "Flood active-area vapor velocity",
                &mut tray.flood_vapor_velocity_m_s,
                Quantity::Velocity,
            ),
        ] {
            required_positive_input(ui, label, value, quantity, units);
        }
        super::column_reference_catalog::browse(
            ui,
            true,
            request == Some(ColumnCatalogAction::Local),
        );
        rate_transport_fields(ui, rate, units, components);
        return;
    }
    if let ColumnInternals::Packed(PackedSectionSpec {
        basis: PackedSectionBasis::PackedHeight { height_m, .. },
        ..
    }) = internals
    {
        opt_field(ui, "Packed height", height_m, Quantity::Length, units);
    }
    opt_field(
        ui,
        "Column diameter",
        &mut rate.diameter_m,
        Quantity::Length,
        units,
    );
    let mut selected = Some(rate.packing);
    packing_chooser(ui, &mut selected, false, units, request);
    if let Some(packing) = selected.filter(|packing| *packing != rate.packing) {
        select_rate_packing(rate, packing);
    }
    super::column_reference_catalog::browse(ui, false, request == Some(ColumnCatalogAction::Local));
    if let Some(data) = rate.packing.data() {
        note_row(
            ui,
            &format!(
                "a = {} m²/m³, ε = {}, Fp = {} 1/m, Fpd = {} 1/m ({})",
                data.specific_area_m2_m3,
                data.void_fraction,
                data.packing_factor_m,
                data.dry_packing_factor_m,
                data.source
            ),
        );
    }
    count_field(ui, "Segments", &mut rate.segments, 1..=MAX_RATE_SEGMENTS);
    RateSection::Methods.heading(ui);
    method_choice(
        ui,
        "Mass transfer",
        &mut rate.correlation,
        [
            (MassTransferCorrelation::Onda1968, "Onda (1968)"),
            (
                MassTransferCorrelation::OndaWithBilletSchultesArea,
                "Onda films with Billet-Schultes area (experimental)",
            ),
            (
                MassTransferCorrelation::BilletSchultes1999,
                "Billet-Schultes films and area (experimental)",
            ),
            (
                MassTransferCorrelation::RochaBravoFair1996,
                "Rocha–Bravo–Fair films and area (experimental)",
            ),
        ],
        |method| method.supports(rate.packing),
    );
    if rate.correlation == MassTransferCorrelation::Onda1968 {
        let name = "Packing critical surface tension";
        let label = ui.label(format!("{name} (N/m)"));
        ui.horizontal(|ui| match &mut rate.critical_surface_tension_n_m {
            Some(value) => {
                fields::field(ui, ValueRole::Specified, |ui| {
                    ui.add(
                        crate::units::decimal_drag(ui, value)
                            .speed(0.001)
                            .range(0.001..=0.5)
                            .clamp_existing_to_range(false),
                    )
                })
                .labelled_by(label.id);
                if ui
                    .small_button("×")
                    .accessible_name(super::field_action_name("Clear", name))
                    .on_hover_text("Clear")
                    .clicked()
                {
                    rate.critical_surface_tension_n_m = None;
                }
            }
            None => {
                if fields::empty_field(
                    ui,
                    ValueRole::Required,
                    crate::ui_style::NUMBER_WIDTH,
                    "Enter value",
                )
                .accessible_name(super::field_action_name("Enter", name))
                .on_hover_text("Critical surface tension of the packing material (Onda 1968)")
                .clicked()
                {
                    rate.critical_surface_tension_n_m = Some(0.05);
                }
            }
        });
        ui.end_row();
    } else if rate.correlation == MassTransferCorrelation::RochaBravoFair1996 {
        contact_angle_field(ui, &mut rate.packing_contact_angle_deg);
        note_row(
            ui,
            "Metal Mellapak 250Y, Tsai Table 6.1 geometry. Minimum liquid load 0.2 m³/(m² h).",
        );
    } else {
        note_row(
            ui,
            "Pre-loading area. Limited to 70% of the selected flood capacity.",
        );
    }
    if rate.packing != Packing::Mellapak250Y {
        let surfaces: Vec<&str> = WettingSurface::ALL.iter().map(|s| s.name()).collect();
        let current = WettingSurface::ALL
            .iter()
            .position(|s| *s == rate.wetting_surface)
            .expect("listed surface");
        let text = ui.label("Packing surface (minimum wetting)");
        ComboBox::from_id_salt("rate-based wetting surface")
            .selected_text(surfaces[current])
            .show_ui(ui, |ui| {
                for (surface, name) in WettingSurface::ALL.iter().zip(&surfaces) {
                    ui.selectable_value(&mut rate.wetting_surface, *surface, *name);
                }
            })
            .response
            .labelled_by(text.id);
        ui.end_row();
    }
    if let Some(index) = choice(
        ui,
        "Pressure profile",
        usize::from(rate.couple_pressure_drop),
        &["Fixed column pressure", "Coupled bed pressure drop"],
    ) {
        rate.couple_pressure_drop = index == 1;
    }
    method_choice(
        ui,
        "Pressure-drop method",
        &mut rate.pressure_drop_correlation,
        [
            (PressureDropCorrelation::Robbins1991, "Robbins (1991)"),
            (
                PressureDropCorrelation::BilletSchultes1999,
                if rate.packing == Packing::Mellapak250Y {
                    "Billet–Schultes pre-loading drop (experimental)"
                } else {
                    "Billet–Schultes (1999)"
                },
            ),
            (PressureDropCorrelation::Stichlmair1989, "Stichlmair (1989)"),
            (
                PressureDropCorrelation::RochaBravoFair1993,
                "Rocha–Bravo–Fair drop (experimental)",
            ),
            (
                PressureDropCorrelation::VendorRating,
                "Vendor or measured rating",
            ),
        ],
        |method| method.supports(rate.packing),
    );
    method_choice(
        ui,
        "Flooding capacity",
        &mut rate.flooding_correlation,
        [
            (FloodingCorrelation::KisterGill, "Kister–Gill"),
            (
                FloodingCorrelation::Stichlmair1989,
                "Stichlmair flood point (1989)",
            ),
            (
                FloodingCorrelation::RochaBravoFair1993,
                "Rocha–Bravo–Fair flood point (experimental)",
            ),
            (FloodingCorrelation::VendorRating, "Vendor-rated capacity"),
        ],
        |method| method.supports(rate.packing),
    );
    if rate.pressure_drop_correlation == PressureDropCorrelation::VendorRating
        || rate.flooding_correlation == FloodingCorrelation::VendorRating
    {
        rate.specified_hydraulics.get_or_insert_default();
    }
    if let Some(rating) = &mut rate.specified_hydraulics {
        if rate.pressure_drop_correlation == PressureDropCorrelation::VendorRating {
            opt_field(
                ui,
                "Bed pressure drop",
                &mut rating.pressure_drop_pa,
                Quantity::PressureDrop,
                units,
            );
        }
        if rate.flooding_correlation == FloodingCorrelation::VendorRating {
            opt_field(
                ui,
                "Rated gas flow at flooding",
                &mut rating.flood_gas_flow_kg_s,
                Quantity::MassFlow,
                units,
            );
        }
        if rate.pressure_drop_correlation == PressureDropCorrelation::VendorRating
            || rate.flooding_correlation == FloodingCorrelation::VendorRating
        {
            note_row(
                ui,
                "Use ratings for this packing, pressure, and liquid load.",
            );
        }
    }
    if rate.pressure_drop_correlation == PressureDropCorrelation::BilletSchultes1999 {
        note_row(
            ui,
            "Billet–Schultes pressure drop uses pre-loading holdup up to 70% of the selected flood capacity.",
        );
    }
    if rate.pressure_drop_correlation == PressureDropCorrelation::Robbins1991
        || rate.flooding_correlation == FloodingCorrelation::KisterGill
    {
        note_row(ui, "Robbins and Kister–Gill are limited to 3 bar absolute.");
    } else if rate.pressure_drop_correlation == PressureDropCorrelation::Stichlmair1989
        || rate.flooding_correlation == FloodingCorrelation::Stichlmair1989
    {
        note_row(
            ui,
            "Stichlmair covers the loading region. Liquid viscosity must be at or below 5 mPa·s.",
        );
    }
    RateSection::Operating.heading(ui);
    optional_field(
        ui,
        "Pressure-drop rating target",
        &mut rate.max_pressure_drop_pa_m,
        Quantity::PressureGradient,
        units,
        false,
    );
    optional_field(
        ui,
        "Flood fraction rating target",
        &mut rate.max_flooding_fraction,
        Quantity::Fraction,
        units,
        false,
    );
    choice(ui, "Film model", 0, &["Effective diffusivity"]);
    rate_transport_fields(ui, rate, units, components);
    note_row(
        ui,
        "Coupled pressure requires gas inlet pressure to reach the calculated bed bottom pressure.",
    );
}

fn rate_transport_fields(
    ui: &mut Ui,
    rate: &mut RateBasedSpec,
    units: UnitDisplay,
    components: &[String],
) {
    value_field(
        ui,
        "Interfacial area factor",
        &mut rate.interfacial_area_factor,
        Quantity::Factor,
        units,
    );
    for (label, list) in [
        (
            "Neglected in gas transport",
            &mut rate.gas_transport_neglected,
        ),
        (
            "Neglected in liquid transport",
            &mut rate.liquid_transport_neglected,
        ),
    ] {
        ui.label(label);
        ui.horizontal_wrapped(|ui| {
            for id in components {
                let mut on = list.contains(id);
                if ui.checkbox(&mut on, id.as_str()).changed() {
                    if on {
                        list.push(id.clone());
                    } else {
                        list.retain(|c| c != id);
                    }
                }
            }
        });
        ui.end_row();
    }
    note_row(
        ui,
        "Trace components (at most 1 mol%) may be left out of a phase's transport properties.",
    );
}

#[derive(Clone)]
struct PackingBrowser {
    filter: Option<PackingFamily>,
    selected: &'static str,
    entering: bool,
}

fn select_rate_packing(rate: &mut RateBasedSpec, packing: Packing) {
    rate.packing = packing;
    let structured = packing == Packing::Mellapak250Y;
    if !rate.correlation.supports(packing) {
        rate.correlation = if structured {
            MassTransferCorrelation::RochaBravoFair1996
        } else {
            MassTransferCorrelation::default()
        };
    }
    if !rate.pressure_drop_correlation.supports(packing) {
        rate.pressure_drop_correlation = if structured {
            PressureDropCorrelation::RochaBravoFair1993
        } else {
            PressureDropCorrelation::default()
        };
    }
    if !rate.flooding_correlation.supports(packing) {
        rate.flooding_correlation = if structured {
            FloodingCorrelation::RochaBravoFair1993
        } else {
            FloodingCorrelation::default()
        };
    }
    // A vendor rating belongs to the previous packing and operating point.
    rate.specified_hydraulics = None;
}

fn method_choice<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    label: &str,
    value: &mut T,
    methods: [(T, &str); N],
    supports: impl Fn(T) -> bool,
) {
    let available: Vec<_> = methods
        .into_iter()
        .filter(|(method, _)| supports(*method))
        .collect();
    let labels: Vec<_> = available.iter().map(|(_, label)| *label).collect();
    let current = available.iter().position(|(method, _)| method == value);
    if let Some(index) = choice(ui, label, current.unwrap_or(usize::MAX), &labels) {
        *value = available[index].0;
    }
}

fn contact_angle_field(ui: &mut Ui, angle_deg: &mut Option<f64>) {
    let decimal = crate::units::decimal_for_context(ui.ctx());
    let caption = ui.label("Packing contact angle (degrees)");
    let id = ui.make_persistent_id("Mellapak contact angle");
    let mut draft = ui
        .data_mut(|data| data.get_temp::<String>(id))
        .unwrap_or_default();
    if !ui.memory(|memory| memory.has_focus(id)) {
        draft = angle_deg
            .map(|angle| decimal.format(angle.to_string()))
            .unwrap_or_default();
    }
    use engineering_desktop_style::{fields, theme::ValueRole};
    let role = if angle_deg.is_some() {
        ValueRole::Specified
    } else {
        ValueRole::Required
    };
    let response = fields::field(ui, role, |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut draft)
                .id(id)
                .font(ui.style().drag_value_text_style.clone())
                .desired_width(crate::ui_style::NUMBER_WIDTH)
                .hint_text("Required"),
        )
    })
    .labelled_by(caption.id);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    FieldLookup::record(ui, "packing contact angle (degrees)", &response);
    if response.changed() {
        *angle_deg = decimal.parse(&draft);
    }
    ui.data_mut(|data| data.insert_temp(id, draft));
    ui.end_row();
}

fn packing_chooser(
    ui: &mut Ui,
    packing: &mut Option<Packing>,
    equilibrium: bool,
    units: UnitDisplay,
    request: Option<ColumnCatalogAction>,
) {
    let id = ui.make_persistent_id(("packing catalog", equilibrium));
    let mut browser = ui.data_mut(|data| data.get_temp::<PackingBrowser>(id));

    ui.label("Packing");
    // Measure wrapped content from the top of the grid row.
    let mut bounds = ui.available_rect_before_wrap();
    bounds.max.x = ui.clip_rect().right();
    bounds.set_height(ui.spacing().interact_size.y);
    let opener = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(bounds)
                .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)),
            |ui| {
                ui.label(packing.map_or("Unspecified", Packing::name));
                if equilibrium
                    && packing.is_some()
                    && (request == Some(ColumnCatalogAction::ClearPacking)
                        || ui
                            .small_button(ColumnCatalogAction::ClearPacking.label())
                            .clicked())
                {
                    *packing = None;
                }
                let command = CommandId::ColumnCatalog(ColumnCatalogAction::Packing).command();
                let opener = command.button(ui, command.label, None);
                if request == Some(ColumnCatalogAction::Packing) || opener.clicked() {
                    browser = Some(PackingBrowser {
                        filter: None,
                        selected: packing.map_or("", Packing::name),
                        entering: true,
                    });
                }
                opener.id
            },
        )
        .inner;
    ui.end_row();

    if let Some(state) = &mut browser {
        let dialog = crate::dialog_focus::modal(ui.ctx(), id, "Packing catalog", |ui| {
            let (first, selection) = crate::ui_style::catalog_dialog_body(ui, "Packing catalog")
                .show(ui, |ui| {
                    packing_catalog_contents(ui, state, equilibrium, units)
                })
                .inner;
            ui.horizontal_wrapped(|ui| {
                let use_packing =
                    ui.add_enabled(selection.is_some(), egui::Button::new("Use packing"));
                let cancel = ui.button("Cancel");
                crate::dialog_focus::tab_edges(ui, &first, &cancel);
                if use_packing.clicked()
                    && let Some(selection) = selection
                {
                    *packing = Some(selection);
                    true
                } else {
                    cancel.clicked()
                }
            })
            .inner
        });
        if dialog.inner || dialog.should_close() {
            browser = None;
            crate::dialog_focus::restore(ui.ctx(), Some(opener));
        }
    }

    ui.data_mut(|data| {
        if let Some(browser) = browser {
            data.insert_temp(id, browser);
        } else {
            data.remove::<PackingBrowser>(id);
        }
    });
}

fn packing_catalog_contents(
    ui: &mut Ui,
    state: &mut PackingBrowser,
    equilibrium: bool,
    units: UnitDisplay,
) -> (egui::Response, Option<Packing>) {
    let decimal = units.decimal();
    let first = ui
        .horizontal_wrapped(|ui| {
            let all = ui.selectable_value(&mut state.filter, None, "All packings");
            crate::dialog_focus::initial(ui, &all, &mut state.entering);
            let random =
                ui.selectable_value(&mut state.filter, Some(PackingFamily::Random), "Random");
            let structured = ui.selectable_value(
                &mut state.filter,
                Some(PackingFamily::Structured),
                "Structured",
            );
            for response in [&all, &random, &structured] {
                if response.gained_focus() {
                    response.scroll_to_me(None);
                }
            }
            all
        })
        .inner;

    let filter = state.filter;
    let visible =
        || packing_catalog().filter(move |entry| filter.is_none_or(|f| f == entry.family));
    if !visible().any(|entry| entry.name == state.selected)
        && let Some(entry) = visible().next()
    {
        state.selected = entry.name;
    }
    egui::Grid::new("packing catalog entries")
        .striped(true)
        .max_col_width((ui.available_width() - 3.0 * ui.spacing().item_spacing.x) / 4.0)
        .show(ui, |ui| {
            let void_heading = format!("Void fraction ({})", units.fraction_symbol("m³/m³"));
            for heading in ["Packing", "Area (m²/m³)", &void_heading, "Use"] {
                ui.strong(heading);
            }
            ui.end_row();
            for entry in visible() {
                let option = ui
                    .add(egui::Button::selectable(state.selected == entry.name, entry.name).wrap());
                if option.gained_focus() {
                    option.scroll_to_me(None);
                }
                if option.clicked() {
                    state.selected = entry.name;
                }
                ui.label(decimal.format(entry.specific_area_m2_m3.to_string()));
                ui.label(units.value(units.si_to_display(Quantity::Fraction, entry.void_fraction)));
                ui.label(match entry.packing {
                    None => "Reference",
                    Some(_) if equilibrium => "HETP",
                    Some(Packing::Mellapak250Y) => "Experimental",
                    Some(_) => "Rate-based",
                });
                ui.end_row();
            }
        });

    let entry = visible().find(|entry| entry.name == state.selected);
    ui.separator();
    if let Some(entry) = entry {
        ui.label(format!(
            "{} packing, {}",
            entry.family.label(),
            entry.material
        ));
        if let Some(size) = entry.nominal_size_m {
            ui.label(format!(
                "Nominal size: {} mm",
                decimal.format((size * 1000.0).to_string())
            ));
        }
        if let Some(url) = entry.reference_url {
            let link = ui.hyperlink_to(entry.source, url);
            if link.gained_focus() {
                link.scroll_to_me(None);
            }
        } else {
            ui.label(entry.source);
        }
        ui.label(if entry.packing.is_some() && equilibrium {
            "Enter the HETP for this case in the section settings."
        } else if entry.packing == Some(Packing::Mellapak250Y) {
            "Experimental methods require a liquid contact angle on the sheet metal."
        } else if entry.packing.is_some() {
            "Choose mass transfer, pressure drop and flooding in the section settings."
        } else {
            "Reference geometry only. Rate-based methods for this packing are not qualified."
        });
    }

    (first, entry.and_then(|entry| entry.packing))
}

fn key_field(ui: &mut Ui, label: &str, key: &mut Option<String>, components: &[String]) {
    let text = ui.label(label);
    let role = if key.is_some() {
        ValueRole::Specified
    } else {
        ValueRole::Required
    };
    let shown = match key.as_deref() {
        None => "Required".to_owned(),
        Some(id) if components.iter().any(|c| c == id) => id.to_owned(),
        Some(id) => format!("{id} (outside package)"),
    };
    let response = fields::field(ui, role, |ui| {
        ComboBox::from_id_salt(label)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(key, None, "Choose a component");
                for id in components {
                    ui.selectable_value(key, Some(id.clone()), id);
                }
            })
            .response
    })
    .labelled_by(text.id);
    FieldLookup::record(ui, label, &response);
    ui.end_row();
}

fn shortcut_form(ui: &mut Ui, s: &mut ShortcutColumnSpec, u: UnitDisplay, components: &[String]) {
    key_field(ui, "Light key", &mut s.light_key, components);
    key_field(ui, "Heavy key", &mut s.heavy_key, components);
    opt_field(
        ui,
        "Light key to distillate",
        &mut s.light_key_recovery,
        Quantity::Fraction,
        u,
    );
    opt_field(
        ui,
        "Heavy key to bottoms",
        &mut s.heavy_key_recovery,
        Quantity::Fraction,
        u,
    );
    opt_field(
        ui,
        "Column pressure",
        &mut s.pressure_pa,
        Quantity::Pressure,
        u,
    );
    let current = match s.condenser {
        ShortcutCondenser::Total => 0,
        ShortcutCondenser::Partial => 1,
    };
    match choice(
        ui,
        "Condenser",
        current,
        &["Total (liquid distillate)", "Partial (vapour distillate)"],
    ) {
        Some(0) => s.condenser = ShortcutCondenser::Total,
        Some(_) => s.condenser = ShortcutCondenser::Partial,
        None => {}
    }
    let current = match s.reflux {
        ShortcutReflux::MinimumMultiple(_) => 0,
        ShortcutReflux::Ratio(_) => 1,
        ShortcutReflux::TheoreticalStages(_) => 2,
    };
    match choice(
        ui,
        "Specify",
        current,
        &["Multiple of minimum", "Reflux ratio", "Theoretical stages"],
    ) {
        Some(0) => s.reflux = ShortcutReflux::MinimumMultiple(None),
        Some(1) => s.reflux = ShortcutReflux::Ratio(None),
        Some(_) => s.reflux = ShortcutReflux::TheoreticalStages(None),
        None => {}
    }
    match &mut s.reflux {
        ShortcutReflux::MinimumMultiple(m) => {
            opt_field(ui, "R / R_min (> 1)", m, Quantity::Factor, u)
        }
        ShortcutReflux::Ratio(r) => opt_field(ui, "Reflux ratio L/D", r, Quantity::Factor, u),
        ShortcutReflux::TheoreticalStages(n) => {
            opt_field(ui, "Theoretical stages (> N_min)", n, Quantity::Factor, u)
        }
    }
    ui.label("FEL tray sizing");
    let mut size_trays = s.tray_sizing.is_some();
    if ui
        .checkbox(&mut size_trays, "Estimate tray count and height")
        .changed()
    {
        s.tray_sizing = size_trays.then(Default::default);
    }
    ui.end_row();
    if let Some(basis) = &mut s.tray_sizing {
        opt_field(
            ui,
            "Overall tray efficiency",
            &mut basis.overall_tray_efficiency,
            Quantity::Fraction,
            u,
        );
        for (label, value) in [
            ("Tray spacing", &mut basis.tray_spacing_m),
            ("Top tangent to top tray", &mut basis.top_allowance_m),
            (
                "Bottom tangent to bottom tray",
                &mut basis.bottom_allowance_m,
            ),
            (
                "Extra tray stack allowance",
                &mut basis.extra_stack_allowance_m,
            ),
        ] {
            opt_field(ui, label, value, Quantity::Length, u);
        }
    }
    // Keep the longer design notes from forcing the shortcut form to take
    // most of the window. The full text wraps below the editable fields.
    let note = |ui: &mut Ui, text: &str| {
        ui.label("");
        let width = (ui.clip_rect().right() - ui.cursor().left()).clamp(120.0, 300.0);
        let text = WidgetText::from(RichText::new(text).small().weak()).into_galley(
            ui,
            Some(TextWrapMode::Wrap),
            width,
            FontSelection::Default,
        );
        ui.label(text);
        ui.end_row();
    };
    note(
        ui,
        match s.condenser {
            ShortcutCondenser::Total => {
                "Stages include the reboiler; the total condenser is not a stage."
            }
            ShortcutCondenser::Partial => {
                "Stages include the reboiler and the partial condenser (stage 1)."
            }
        },
    );
    note(
        ui,
        "Fenske–Underwood–Gilliland estimate. Recoveries lie strictly between 0 and 1 and sum to more than 1.",
    );
    note(
        ui,
        "Volatilities come from the package. Keys must be adjacent in volatility.",
    );
    note(
        ui,
        "Condenser and reboiler at column pressure. Bottoms leave as saturated liquid; the distillate as saturated liquid (total) or vapour (partial).",
    );
    note(
        ui,
        "Feed components are limited to methane, ethane, propane, nitrogen and CO2 between 200 and 350 K.",
    );
}
