use domain::{ConnectionId, ObjectKind};
use gpui::{Action, SharedString, actions};

actions!(
    workspace,
    [
        ToggleLeftDock,
        ToggleRightDock,
        NewConnection,
        NewQuery,
        CloseActiveItem,
        CloseOtherItems,
        CloseItemsToTheRight,
        CloseAllItems,
        ActivateNextItem,
        ActivatePreviousItem,
        ToggleCommandPalette,
        OpenSettings,
        OpenConsole,
        ToggleNotifications,
        FocusExplorer,
        FocusSearch,
        FocusHistory,
        FocusSavedQueries,
        SignOut,
        Quit,
        ShowWhatsNew,
        ShowWelcome,
        OpenActiveDiagram,
        ImportConnections,
        ImportConnectionsFile,
        ExportSettings,
        NewNotebook,
        ImportSettings,
        OpenDemo,
        OpenAiSettings,
        OpenAbout,
        CheckForUpdates,
    ]
);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenTable {
    pub connection: ConnectionId,
    pub name: SharedString,
    pub kind: ObjectKind,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenStructure {
    pub connection: ConnectionId,
    pub name: SharedString,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct CompareTable {
    pub connection: ConnectionId,
    pub name: SharedString,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct TransferData {
    pub connection: Option<ConnectionId>,
    pub table: Option<SharedString>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct ImportData {
    pub connection: Option<ConnectionId>,
    pub table: Option<SharedString>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenNotebook {
    pub id: Option<u32>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct GenerateData {
    pub connection: ConnectionId,
    pub table: SharedString,
    pub rows: usize,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct CompareSchemas {
    pub connection: Option<ConnectionId>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct BackupDatabase {
    pub connection: Option<ConnectionId>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct ServerActivity {
    pub connection: Option<ConnectionId>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct ManageRoles {
    pub connection: ConnectionId,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenDiagram {
    pub connection: ConnectionId,
    pub schema: Option<SharedString>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum StructureFocus {
    Ddl,
    Column(SharedString),
    AlterColumn(SharedString),
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenStructureAt {
    pub connection: ConnectionId,
    pub name: SharedString,
    pub focus: StructureFocus,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenSql {
    pub connection: Option<ConnectionId>,
    pub title: SharedString,
    pub sql: SharedString,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct InsertSql {
    pub connection: Option<ConnectionId>,
    pub sql: SharedString,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct SemanticSearchDatabase {
    pub connection: ConnectionId,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenRelated {
    pub connection: ConnectionId,
    pub title: SharedString,
    pub sql: SharedString,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenReferencedRow {
    pub connection: ConnectionId,
    pub table: SharedString,
    pub filters: Vec<(SharedString, SharedString)>,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct ActivateConnection {
    pub connection: ConnectionId,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct EditConnection {
    pub connection: ConnectionId,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenSavedQuery {
    pub id: u32,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = workspace, no_json)]
pub struct RevealSavedQuery {
    pub id: u32,
}
