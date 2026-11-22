use std::rc::Rc;

use actions::{assistant, query, workspace as ws};
use gpui::{Action, FocusHandle};
use ui::prelude::*;

use crate::entry::{EntryKind, Leading, PaletteEntry, Section};

pub(crate) struct CommandSpec {
    pub title: &'static str,
    pub icon: IconName,
    pub keywords: &'static str,
    pub build: fn() -> Box<dyn Action>,
}

pub(crate) const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        title: "New query",
        icon: IconName::FilePlus,
        keywords: "sql editor tab untitled",
        build: || Box::new(ws::NewQuery),
    },
    CommandSpec {
        title: "New connection",
        icon: IconName::Plug,
        keywords: "database add server driver",
        build: || Box::new(ws::NewConnection),
    },
    CommandSpec {
        title: "Run query",
        icon: IconName::Play,
        keywords: "execute statement",
        build: || Box::new(query::RunQuery),
    },
    CommandSpec {
        title: "Cancel query",
        icon: IconName::Stop,
        keywords: "abort stop running",
        build: || Box::new(query::CancelQuery),
    },
    CommandSpec {
        title: "Explain query",
        icon: IconName::Workflow,
        keywords: "plan analyze",
        build: || Box::new(query::ExplainQuery),
    },
    CommandSpec {
        title: "Format query",
        icon: IconName::Wand,
        keywords: "prettify beautify indent",
        build: || Box::new(query::FormatQuery),
    },
    CommandSpec {
        title: "Save query",
        icon: IconName::Save,
        keywords: "bookmark store",
        build: || Box::new(query::SaveQuery),
    },
    CommandSpec {
        title: "Toggle results",
        icon: IconName::PanelBottom,
        keywords: "grid output hide show",
        build: || Box::new(query::ToggleResults),
    },
    CommandSpec {
        title: "Chart the results",
        icon: IconName::BarChart,
        keywords: "graph plot bars line pie pivot table group summarize aggregate",
        build: || Box::new(query::ChartResults),
    },
    CommandSpec {
        title: "Toggle sidebar",
        icon: IconName::PanelLeft,
        keywords: "left dock hide show",
        build: || Box::new(ws::ToggleLeftDock),
    },
    CommandSpec {
        title: "Open schema diagram",
        icon: IconName::Workflow,
        keywords: "er erd entity relationship tables foreign keys model",
        build: || Box::new(ws::OpenActiveDiagram),
    },
    CommandSpec {
        title: "Transfer data between connections",
        icon: IconName::ArrowLeftRight,
        keywords: "copy migrate export import dump sql file move tables",
        build: || {
            Box::new(ws::TransferData {
                connection: None,
                table: None,
            })
        },
    },
    CommandSpec {
        title: "Back up or restore a database",
        icon: IconName::HardDrive,
        keywords: "backup dump pg_dump mysqldump restore pg_restore archive copy snapshot",
        build: || Box::new(ws::BackupDatabase { connection: None }),
    },
    CommandSpec {
        title: "Compact this Cryo AI chat",
        icon: IconName::Sparkles,
        keywords: "assistant ai summarize summary context shorten compress memory",
        build: || Box::new(assistant::CompactChat),
    },
    CommandSpec {
        title: "Open settings",
        icon: IconName::Settings,
        keywords: "preferences config theme",
        build: || Box::new(ws::OpenSettings),
    },
    CommandSpec {
        title: "Open the demo database",
        icon: IconName::Database,
        keywords: "sample example try shop sqlite tutorial",
        build: || Box::new(ws::OpenDemo),
    },
    CommandSpec {
        title: "Import connections from DBeaver, DataGrip or TablePlus",
        icon: IconName::Upload,
        keywords: "migrate other client data sources jetbrains dbeaver tableplus datagrip",
        build: || Box::new(ws::ImportConnections),
    },
    CommandSpec {
        title: "Import connections from a file",
        icon: IconName::FolderOpen,
        keywords: "data-sources.json dataSources.xml Connections.plist dbeaver datagrip tableplus",
        build: || Box::new(ws::ImportConnectionsFile),
    },
    CommandSpec {
        title: "Export settings to a file",
        icon: IconName::Download,
        keywords: "backup preferences sync another computer share theme editor",
        build: || Box::new(ws::ExportSettings),
    },
    CommandSpec {
        title: "Import settings from a file",
        icon: IconName::Upload,
        keywords: "restore preferences sync another computer theme editor",
        build: || Box::new(ws::ImportSettings),
    },
    CommandSpec {
        title: "New notebook",
        icon: IconName::FileText,
        keywords: "sql notebook cells notes report analysis markdown",
        build: || Box::new(ws::NewNotebook),
    },
    CommandSpec {
        title: "Open the latest notebook",
        icon: IconName::FileText,
        keywords: "sql notebook cells notes report recent",
        build: || Box::new(ws::OpenNotebook { id: None }),
    },
    CommandSpec {
        title: "Compare schemas",
        icon: IconName::GitCompare,
        keywords: "diff migration script alter tables columns indexes sync structure",
        build: || Box::new(ws::CompareSchemas { connection: None }),
    },
    CommandSpec {
        title: "Server activity",
        icon: IconName::Activity,
        keywords: "sessions processes processlist pg_stat_activity locks blocked kill cancel monitor running queries",
        build: || Box::new(ws::ServerActivity { connection: None }),
    },
    CommandSpec {
        title: "Import data from a file",
        icon: IconName::Upload,
        keywords: "csv tsv json excel xlsx spreadsheet load upload rows table",
        build: || {
            Box::new(ws::ImportData {
                connection: None,
                table: None,
            })
        },
    },
    CommandSpec {
        title: "Toggle Cryo AI",
        icon: IconName::Sparkles,
        keywords: "assistant ai chat help right dock panel",
        build: || Box::new(assistant::ToggleAssistant),
    },
    CommandSpec {
        title: "Toggle Cryo AI full screen",
        icon: IconName::Maximize2,
        keywords: "assistant ai chat zoom expand fullscreen",
        build: || Box::new(assistant::ToggleAssistantFullscreen),
    },
    CommandSpec {
        title: "New Cryo AI chat",
        icon: IconName::MessageSquarePlus,
        keywords: "assistant ai conversation",
        build: || Box::new(assistant::NewChat),
    },
    CommandSpec {
        title: "Open console",
        icon: IconName::Terminal,
        keywords: "log output messages",
        build: || Box::new(ws::OpenConsole),
    },
    CommandSpec {
        title: "Focus explorer",
        icon: IconName::ListTree,
        keywords: "schema tree objects",
        build: || Box::new(ws::FocusExplorer),
    },
    CommandSpec {
        title: "Focus search catalog",
        icon: IconName::Search,
        keywords: "find objects",
        build: || Box::new(ws::FocusSearch),
    },
    CommandSpec {
        title: "Focus history",
        icon: IconName::History,
        keywords: "recent executed",
        build: || Box::new(ws::FocusHistory),
    },
    CommandSpec {
        title: "Focus saved queries",
        icon: IconName::Bookmark,
        keywords: "snippets library",
        build: || Box::new(ws::FocusSavedQueries),
    },
    CommandSpec {
        title: "Toggle notifications",
        icon: IconName::Bell,
        keywords: "alerts inbox",
        build: || Box::new(ws::ToggleNotifications),
    },
    CommandSpec {
        title: "Next tab",
        icon: IconName::ArrowRight,
        keywords: "switch item",
        build: || Box::new(ws::ActivateNextItem),
    },
    CommandSpec {
        title: "Previous tab",
        icon: IconName::ArrowLeft,
        keywords: "switch item",
        build: || Box::new(ws::ActivatePreviousItem),
    },
    CommandSpec {
        title: "Close tab",
        icon: IconName::Close,
        keywords: "item editor",
        build: || Box::new(ws::CloseActiveItem),
    },
    CommandSpec {
        title: "Close other tabs",
        icon: IconName::Close,
        keywords: "items",
        build: || Box::new(ws::CloseOtherItems),
    },
    CommandSpec {
        title: "Close all tabs",
        icon: IconName::Close,
        keywords: "items",
        build: || Box::new(ws::CloseAllItems),
    },
    CommandSpec {
        title: "What's new in Cryo",
        icon: IconName::Sparkles,
        keywords: "release notes changelog version update news",
        build: || Box::new(ws::ShowWhatsNew),
    },
    CommandSpec {
        title: "Welcome tour",
        icon: IconName::Info,
        keywords: "onboarding getting started theme import cryodb",
        build: || Box::new(ws::ShowWelcome),
    },
    CommandSpec {
        title: "Quit Cryo",
        icon: IconName::Power,
        keywords: "exit close app",
        build: || Box::new(ws::Quit),
    },
];

pub(crate) fn command_entries(window: &Window, focus: Option<&FocusHandle>) -> Vec<PaletteEntry> {
    COMMANDS
        .iter()
        .map(|spec| {
            let action = (spec.build)();
            let binding = focus
                .and_then(|focus| window.highest_precedence_binding_for_action_in(&*action, focus))
                .or_else(|| window.highest_precedence_binding_for_action(&*action));
            PaletteEntry {
                key: SharedString::new_static(spec.title),
                section: Section::Commands,
                leading: Leading::Icon(spec.icon, Color::Muted),
                title: SharedString::new_static(ui::t(spec.title)),
                detail: None,
                hint: binding.as_ref().map(ui::key_binding_text),
                highlight: None,
                action: Rc::from(action),
                kind: EntryKind::Command,
            }
        })
        .collect()
}
