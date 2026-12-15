use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, Context, Event, EventFilter, Galley, Id, Key, Modifiers, Rect, Response,
    RichText, ScrollArea, Sense, Stroke, TextEdit, TextStyle, Ui, accesskit, vec2,
};
use flowsheet_core::{CalculationStatus, PaletteCategory, UnitKind};
use property_packages::PackageDescriptor;

use super::FlowsheetApp;
use crate::{
    symbols::{Theme, draw_palette_unit},
    ui_style,
    unit_availability::missing_capability,
};

const RECENTS_KEY: &str = "palette_recents_v1";
const RECENT_LIMIT: usize = 4;
const FILTER_LABEL: &str = "Filter units";
const DRAWN_ONLY: &str = "drawn only";

#[derive(Default)]
pub(super) struct Palette {
    // Categories toggled away from their default, independent of the filter.
    toggled: BTreeSet<PaletteCategory>,
    filter: String,
    recent: Vec<UnitKind>,
}

impl Palette {
    pub(super) fn load_recents(&mut self, storage: Option<&dyn eframe::Storage>) {
        let names: Vec<String> = storage
            .and_then(|storage| eframe::get_value(storage, RECENTS_KEY))
            .unwrap_or_default();
        // The v1 identifiers are Rust variant names, independent of display labels.
        let mut seen = BTreeSet::new();
        self.recent = names
            .iter()
            .filter_map(|name| {
                palette_categories()
                    .flat_map(palette_kinds)
                    .find(|kind| format!("{kind:?}") == *name)
            })
            .filter(|kind| seen.insert(*kind))
            .take(RECENT_LIMIT)
            .collect();
    }

    pub(super) fn save_recents(&self, storage: &mut dyn eframe::Storage) {
        let names: Vec<_> = self.recent.iter().map(|kind| format!("{kind:?}")).collect();
        eframe::set_value(storage, RECENTS_KEY, &names);
    }

    pub(super) fn record_placement(&mut self, kind: UnitKind) {
        self.recent.retain(|recent| *recent != kind);
        self.recent.insert(0, kind);
        self.recent.truncate(RECENT_LIMIT);
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        interactive: bool,
        package: Option<&PackageDescriptor>,
    ) -> Option<UnitKind> {
        ui.add_space(ui_style::PANEL_TOP_SPACE);
        let heading = if ui_style::short_workspace(ui) && ui.available_width() < 110.0 {
            "Units"
        } else {
            "Unit operations"
        };
        ui.heading(RichText::new(heading).strong());

        let filter_id = filter_id();
        let owns_focus = ui.memory(|mem| {
            mem.has_focus(filter_id)
                || (mem.focused().is_none() && mem.had_focus_last_frame(filter_id))
        });
        let cleared = interactive
            && owns_focus
            && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        if cleared {
            self.filter.clear();
            focus_filter(ui.ctx());
        }
        let mut focus_first = interactive
            && owns_focus
            && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::ArrowDown));
        let field = ui.add(
            TextEdit::singleline(&mut self.filter)
                .id(filter_id)
                .hint_text(FILTER_LABEL)
                .desired_width(ui.available_width())
                .event_filter(EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                    ..Default::default()
                }),
        );
        ui.ctx()
            .accesskit_node_builder(field.id, |node| node.set_label(FILTER_LABEL));
        let query = self.filter.trim().to_lowercase();
        let filtering = !query.is_empty();

        let groups: Vec<_> = palette_categories()
            .filter_map(|category| {
                let matches_category = category.label().to_lowercase().contains(&query);
                let kinds: Vec<_> = palette_kinds(category)
                    .filter(|kind| matches_category || kind.label().to_lowercase().contains(&query))
                    .collect();
                (!kinds.is_empty()).then_some((category, kinds))
            })
            .collect();
        let count = groups.iter().map(|(_, kinds)| kinds.len()).sum::<usize>();
        // Keep the live region present before the first keystroke so a change
        // to its label can be announced by assistive technology.
        let status = ui.make_persistent_id("palette_filter_status");
        ui.ctx().accesskit_node_builder(status, |node| {
            node.set_role(accesskit::Role::Status);
            node.set_live(accesskit::Live::Polite);
            node.set_live_atomic();
            if filtering {
                node.set_label(match count {
                    1 => "1 matching unit".into(),
                    _ => format!("{count} matching units"),
                });
            }
        });

        let mut selected = self.show_recents(ui, package);
        ui.add_space(ui_style::PANEL_TOP_SPACE);
        let mut scroll = ScrollArea::vertical()
            .id_salt(("palette_results", filtering))
            .min_scrolled_height(0.0)
            .auto_shrink([false, true]);
        if field.changed() && filtering {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        scroll.show(ui, |ui| {
            ui.visuals_mut().collapsing_header_frame = true;
            ui.spacing_mut().indent = 2.0 * ui.spacing().item_spacing.x;
            if groups.is_empty() {
                ui.label("No matching units.");
            }
            for (category, kinds) in groups {
                let items = |ui: &mut Ui| {
                    for kind in kinds.iter().copied() {
                        let response = ui.push_id(kind, |ui| palette_item(ui, kind, package)).inner;
                        if std::mem::take(&mut focus_first) {
                            response.request_focus();
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            selected = Some(kind);
                        }
                    }
                };
                if filtering {
                    ui.strong(category.label());
                    ui.indent(("filtered", category), items);
                } else {
                    let open = self.category_open(category);
                    let calculated = kinds
                        .iter()
                        .filter(|kind| !drawn_only(**kind, package))
                        .count();
                    let response =
                        egui::CollapsingHeader::new(RichText::new(category.label()).strong())
                            .id_salt(("palette", category))
                            .open(Some(open))
                            .show(ui, items);
                    let header = response
                        .header_response
                        .on_hover_text(format!("{calculated} of {} calculated", kinds.len()));
                    if interactive && header.clicked() {
                        self.set_category_open(category, !open);
                    }
                }
            }
        });
        selected.filter(|_| interactive)
    }

    fn show_recents(&self, ui: &mut Ui, package: Option<&PackageDescriptor>) -> Option<UnitKind> {
        if self.recent.is_empty() {
            return None;
        }
        ui.add_space(ui_style::PANEL_TOP_SPACE);
        ui.strong("Recent");
        ui.horizontal(|ui| {
            let gap = 2.0;
            ui.spacing_mut().item_spacing.x = gap;
            let row_width = ui.available_width() - (RECENT_LIMIT - 1) as f32 * gap;
            let tile_width = row_width / RECENT_LIMIT as f32;
            let drawn_count = self
                .recent
                .iter()
                .filter(|kind| drawn_only(**kind, package))
                .count();
            let icon_slots = (RECENT_LIMIT - drawn_count) as f32;
            let mut drawn_width = tile_width;
            let tag = (drawn_count > 0).then(|| {
                let tag = text(ui, "drawn\nonly", TextStyle::Small, f32::INFINITY);
                // Give tagged tiles enough room for both words while keeping
                // a usable icon preview in the other slots.
                let max_width =
                    (row_width - icon_slots * tile_width.min(22.0)) / drawn_count as f32;
                drawn_width = tag
                    .size()
                    .x
                    .ceil()
                    .clamp(tile_width, max_width.max(tile_width));
                if tag.size().x > drawn_width {
                    text(ui, "drawn\nonly", TextStyle::Small, drawn_width)
                } else {
                    tag
                }
            });
            let icon_width = (row_width - drawn_count as f32 * drawn_width) / icon_slots.max(1.0);
            let mut selected = None;
            for kind in self.recent.iter().copied() {
                let width = if drawn_only(kind, package) {
                    drawn_width
                } else {
                    icon_width
                };
                let response = ui.push_id(("recent", kind), |ui| {
                    recent_tile(ui, kind, width, tag.as_ref(), package)
                });
                if response.inner.clicked() {
                    selected = Some(kind);
                }
            }
            selected
        })
        .inner
    }

    fn category_open(&self, category: PaletteCategory) -> bool {
        palette_open_by_default(category) != self.toggled.contains(&category)
    }

    fn set_category_open(&mut self, category: PaletteCategory, open: bool) {
        if open == palette_open_by_default(category) {
            self.toggled.remove(&category);
        } else {
            self.toggled.insert(category);
        }
    }
}

fn filter_id() -> Id {
    Id::unique("palette_filter")
}

pub(super) fn focus_filter(ctx: &Context) {
    ctx.memory_mut(|mem| mem.request_focus(filter_id()));
    ctx.request_repaint();
}

pub(super) fn take_filter_shortcut(ctx: &Context) -> bool {
    if ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) {
        return false;
    }
    ctx.input_mut(|input| {
        // Use the produced character on keyboard layouts with a shifted slash.
        // The unmodified key also covers keyboard input without a text event.
        if input.modifiers.command || input.modifiers.ctrl || input.modifiers.mac_cmd {
            return false;
        }
        let pressed = input.consume_key(Modifiers::NONE, Key::Slash);
        let before = input.events.len();
        input
            .events
            .retain(|event| !matches!(event, Event::Text(text) if text == "/"));
        pressed || before != input.events.len()
    })
}

/// Whether a palette category is open when the application starts.
pub fn palette_open_by_default(category: PaletteCategory) -> bool {
    matches!(
        category,
        PaletteCategory::Streams
            | PaletteCategory::MixingSplitting
            | PaletteCategory::Separators
            | PaletteCategory::HeatTransfer
            | PaletteCategory::PressureChange
    )
}

impl FlowsheetApp {
    /// Whether a palette category is expanded when the filter is clear.
    pub fn palette_category_open(&self, category: PaletteCategory) -> bool {
        self.palette.category_open(category)
    }

    /// Expands or collapses a palette category.
    pub fn set_palette_category_open(&mut self, category: PaletteCategory, open: bool) {
        self.palette.set_category_open(category, open);
    }
}

pub(super) fn palette_categories() -> impl Iterator<Item = PaletteCategory> {
    PaletteCategory::ALL.into_iter()
}

pub(super) fn palette_kinds(category: PaletteCategory) -> impl Iterator<Item = UnitKind> {
    category
        .kinds()
        .filter(move |kind| category != PaletteCategory::Solids || kind.calculation_planned())
        .filter(|kind| !matches!(kind, UnitKind::Multiplier | UnitKind::Selector))
}

fn drawn_only(kind: UnitKind, package: Option<&PackageDescriptor>) -> bool {
    !kind.calculation_planned()
        || package.is_some_and(|p| {
            !p.capabilities.flowsheet_solve
                || missing_capability(p.capabilities, kind, None).is_some()
        })
}

fn package_reason(
    kind: UnitKind,
    package: Option<&PackageDescriptor>,
) -> Option<Cow<'static, str>> {
    let package = package?;
    if !package.capabilities.flowsheet_solve {
        return Some(Cow::Borrowed(package.limitations));
    }
    if !kind.calculation_planned() {
        return None;
    }
    missing_capability(package.capabilities, kind, None)
        .map(|requirement| Cow::Owned(requirement.reason(package)))
}

fn palette_item(ui: &mut Ui, kind: UnitKind, package: Option<&PackageDescriptor>) -> Response {
    const ICON_HEIGHT: f32 = 30.0;
    const MIN_LABEL_WIDTH: f32 = 72.0;

    let padding = ui.spacing().button_padding;
    let gap = ui.spacing().item_spacing.x;
    let width = ui.available_width();
    let icon_width = (width - 2.0 * padding.x - gap - MIN_LABEL_WIDTH).clamp(28.0, 44.0);
    let label_x = padding.x + icon_width + gap;
    let wrap = (width - label_x - padding.x).max(1.0);
    let name = text(ui, kind.label(), TextStyle::Body, wrap);
    let reason = package_reason(kind, package);
    let tag = (reason.is_some() || !kind.calculation_planned())
        .then(|| text(ui, DRAWN_ONLY, TextStyle::Small, wrap));
    // Keep the first line at the same height as in the calculated rows.
    let line_height = ui.text_style_height(&TextStyle::Body);
    let label_y = padding.y + (ICON_HEIGHT - line_height).max(0.0) / 2.0;
    let tag_y = label_y + name.size().y;
    let height = (tag_y + tag.as_ref().map_or(0.0, |tag| tag.size().y) + padding.y)
        .max(ICON_HEIGHT + 2.0 * padding.y);
    let (response, color) = unit_button(
        ui,
        kind,
        vec2(width, height),
        kind.label(),
        reason.as_deref(),
    );
    let rect = response.rect;
    let icon_area = Rect::from_min_size(rect.min + padding, vec2(icon_width, ICON_HEIGHT));
    draw_palette_unit(ui.painter(), kind, icon_area, Stroke::new(1.2, color));
    ui.painter()
        .galley(rect.min + vec2(label_x, label_y), name, color);
    if let Some(tag) = tag {
        ui.painter()
            .galley(rect.min + vec2(label_x, tag_y), tag, color);
    }
    response
}

fn recent_tile(
    ui: &mut Ui,
    kind: UnitKind,
    width: f32,
    tag: Option<&Arc<Galley>>,
    package: Option<&PackageDescriptor>,
) -> Response {
    const ICON_HEIGHT: f32 = 24.0;
    let tag_height = tag.map_or(0.0, |tag| tag.size().y);
    let height = ICON_HEIGHT + tag_height + 2.0 * ui.spacing().button_padding.y;
    let label = format!("Recent {}", kind.label());
    let reason = package_reason(kind, package);
    let (response, color) = unit_button(ui, kind, vec2(width, height), &label, reason.as_deref());
    let rect = response.rect;
    let icon_area = Rect::from_min_size(
        rect.min + vec2(2.0, ui.spacing().button_padding.y),
        vec2((width - 4.0).max(1.0), ICON_HEIGHT),
    );
    draw_palette_unit(ui.painter(), kind, icon_area, Stroke::new(1.2, color));
    if let Some(tag) = tag
        && (reason.is_some() || !kind.calculation_planned())
    {
        let x = rect.center().x - tag.size().x / 2.0;
        ui.painter()
            .galley(egui::pos2(x, icon_area.bottom()), tag.clone(), color);
    }
    response
}

fn text(ui: &Ui, value: &str, style: TextStyle, wrap: f32) -> Arc<Galley> {
    ui.painter().layout(
        value.to_owned(),
        style.resolve(ui.style()),
        Color32::PLACEHOLDER,
        wrap,
    )
}

fn unit_button(
    ui: &mut Ui,
    kind: UnitKind,
    size: egui::Vec2,
    label: &str,
    package_reason: Option<&str>,
) -> (Response, Color32) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 4, visuals.weak_bg_fill);
    }
    Theme::for_ui(ui).focus_outline(ui, &response, 0.0);
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));

    let name = kind.label().to_lowercase();
    if let Some(reason) = package_reason {
        let description = format!("Drawn only. {reason}");
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(&description));
        return (
            response.on_hover_text(format!("Place a {name}. {description}")),
            ui.visuals().weak_text_color(),
        );
    }
    let (hover, color) = match kind.calculation_status() {
        CalculationStatus::Calculated => (format!("Place a {name}"), visuals.text_color()),
        CalculationStatus::DrawnOnly(reason) => {
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_description("Drawn only. This unit is not calculated.");
            });
            let issue = kind
                .issue()
                .map_or_else(String::new, |n| format!(" (#{n})"));
            (
                format!(
                    "Place a {name} — drawn only: it {reason}{issue}. A flowsheet containing it cannot be solved yet."
                ),
                ui.visuals().weak_text_color(),
            )
        }
    };
    (response.on_hover_text(hover), color)
}
