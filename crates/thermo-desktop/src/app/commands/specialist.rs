use flowsheet_project::UtilityProfileId;

use super::CommandId;
use crate::editor::Editor;

impl CommandId {
    pub(super) fn specialist_search_terms(self) -> &'static str {
        match self {
            Self::PropertyModel => "property model",
            Self::ChangeModel => "change model property package",
            Self::Worksheet(WorksheetAction::Open) => "spreadsheet",
            Self::Worksheet(WorksheetAction::Import) => "worksheet spreadsheet import",
            Self::Worksheet(WorksheetAction::Export | WorksheetAction::Set) => {
                "worksheet spreadsheet"
            }
            Self::Analysis(AnalysisAction::Run) => "analysis actions property tp",
            Self::Analysis(AnalysisAction::Estimate) => "analysis actions amine mea screening",
            Self::CalculatePhasePlot => "analysis actions stream phase envelope",
            Self::ColumnCatalog(_) => "column catalogs internals",
            Self::Utility(_) => "utility profile actions",
            Self::Study(_) => "study actions",
            Self::RecycleMethod(_) => "recycle method",
            Self::CopyTable | Self::CopyMessages | Self::CopyEnergyStreams | Self::StreamRows => {
                "results"
            }
            _ => "",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnalysisAction {
    Run,
    Estimate,
}

impl AnalysisAction {
    pub(crate) const ALL: [Self; 2] = [Self::Run, Self::Estimate];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Run => "Run analysis",
            Self::Estimate => "Estimate CO₂ partial pressure",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColumnCatalogAction {
    Packing,
    Local,
    ClearPacking,
}

impl ColumnCatalogAction {
    pub(crate) const ALL: [Self; 3] = [Self::Packing, Self::Local, Self::ClearPacking];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Packing => "Browse packings",
            Self::Local => "Browse local catalog",
            Self::ClearPacking => "Clear packing",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorksheetAction {
    Open,
    Import,
    Export,
    Set,
}

impl WorksheetAction {
    pub(crate) const ALL: [Self; 4] = [Self::Open, Self::Import, Self::Export, Self::Set];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Open => "Open worksheet",
            Self::Import => "Replace cells from CSV…",
            Self::Export => "Export values to CSV…",
            Self::Set => "Export cell via Set",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UtilityAction {
    New,
    Edit(Option<UtilityProfileId>),
    Delete(Option<UtilityProfileId>),
    Save,
    Cancel,
}

impl UtilityAction {
    pub(crate) const GENERAL: [Self; 3] = [Self::New, Self::Save, Self::Cancel];

    pub(crate) fn profile(self) -> Option<UtilityProfileId> {
        match self {
            Self::Edit(id) | Self::Delete(id) => id,
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::New => "New utility profile",
            Self::Edit(_) => "Edit utility profile",
            Self::Delete(_) => "Delete utility profile",
            Self::Save => "Save utility profile",
            Self::Cancel => "Cancel utility profile edit",
        }
    }
}

pub(in crate::app) fn utility_profile_commands(editor: &Editor) -> Vec<CommandId> {
    let mut actions = Vec::new();
    for (id, _) in editor.utilities.profiles() {
        actions.extend([
            UtilityAction::Edit(Some(id)),
            UtilityAction::Delete(Some(id)),
        ]);
    }
    if actions.is_empty() {
        actions.extend([UtilityAction::Edit(None), UtilityAction::Delete(None)]);
    }
    actions.into_iter().map(CommandId::Utility).collect()
}
