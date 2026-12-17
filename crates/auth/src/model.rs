use domain::{DriverKind, Environment};
use gpui::SharedString;
use ui::t;
use ui::{Color, IconName, TextInput};

use crate::drivers;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Section {
    Connection,
    Authentication,
    Security,
    Ssh,
    Options,
    Advanced,
    General,
}

impl Section {
    pub(crate) const ALL: [Self; 7] = [
        Self::Connection,
        Self::Authentication,
        Self::Security,
        Self::Ssh,
        Self::Options,
        Self::Advanced,
        Self::General,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Connection => t("Connection method"),
            Self::Authentication => t("Authentication"),
            Self::Security => "SSL/TLS",
            Self::Ssh => t("SSH tunnel"),
            Self::Options => t("Session & timeouts"),
            Self::Advanced => t("Driver parameters"),
            Self::General => t("Group & color"),
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            Self::Connection => IconName::Server,
            Self::Authentication => IconName::Key,
            Self::Security => IconName::Shield,
            Self::Ssh => IconName::Terminal,
            Self::Options => IconName::Settings,
            Self::Advanced => IconName::Wrench,
            Self::General => IconName::Tag,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Connection => "section-connection",
            Self::Authentication => "section-auth",
            Self::Security => "section-ssl",
            Self::Ssh => "section-ssh",
            Self::Options => "section-options",
            Self::Advanced => "section-advanced",
            Self::General => "section-general",
        }
    }

    pub(crate) fn applies_to(self, driver: DriverKind) -> bool {
        !matches!(self, Self::Authentication | Self::Security | Self::Ssh)
            || !drivers::is_file(driver)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Method {
    HostPort,
    Socket,
    Url,
}

impl Method {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::HostPort => t("Host & port"),
            Self::Socket => t("Socket"),
            Self::Url => t("Connection URL"),
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            Self::HostPort => IconName::Server,
            Self::Socket => IconName::Plug,
            Self::Url => IconName::Link,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AuthMethod {
    Password,
    NoAuth,
    CloudToken,
    Kerberos,
    Windows,
    Ldap,
    Certificate,
}

impl AuthMethod {
    pub(crate) fn label(self, driver: DriverKind) -> &'static str {
        match (self, driver) {
            (Self::Password, DriverKind::SqlServer) => t("SQL Server authentication"),
            (Self::Password, DriverKind::MongoDb) => t("Username & password (SCRAM)"),
            (Self::Password, DriverKind::Redis) => t("Password / ACL user"),
            (Self::Password, _) => t("Username & password"),
            (Self::NoAuth, _) => t("No authentication"),
            (Self::CloudToken, DriverKind::SqlServer) => t("Microsoft Entra ID token"),
            (Self::CloudToken, DriverKind::MongoDb) => "AWS IAM",
            (Self::CloudToken, _) => t("IAM / cloud token"),
            (Self::Kerberos, _) => t("Kerberos / GSSAPI"),
            (Self::Windows, _) => t("Windows integrated"),
            (Self::Ldap, _) => "LDAP",
            (Self::Certificate, DriverKind::MongoDb) => t("X.509 certificate"),
            (Self::Certificate, DriverKind::Oracle) => t("Oracle Wallet"),
            (Self::Certificate, _) => t("Client certificate"),
        }
    }

    pub(crate) fn short(self) -> &'static str {
        match self {
            Self::Password => t("Password"),
            Self::NoAuth => t("No auth"),
            Self::CloudToken => t("IAM token"),
            Self::Kerberos => "Kerberos",
            Self::Windows => t("Windows"),
            Self::Ldap => "LDAP",
            Self::Certificate => t("Certificate"),
        }
    }

    pub(crate) fn uses_user(self) -> bool {
        matches!(
            self,
            Self::Password | Self::CloudToken | Self::Kerberos | Self::Ldap
        )
    }

    pub(crate) fn uses_secret(self) -> bool {
        matches!(self, Self::Password | Self::CloudToken | Self::Ldap)
    }

    pub(crate) fn user_label(self) -> &'static str {
        match self {
            Self::Kerberos => t("Principal"),
            _ => t("User"),
        }
    }

    pub(crate) fn secret_label(self) -> &'static str {
        match self {
            Self::CloudToken => t("Token"),
            _ => t("Password"),
        }
    }

    pub(crate) fn note(self) -> Option<&'static str> {
        match self {
            Self::Password => None,
            Self::Ldap => Some(t(
                "LDAP sends the password to the server as is, so Cryo only connects over SSL/TLS.",
            )),
            Self::NoAuth => Some(t(
                "Cryo connects without credentials. Only use this on trusted networks.",
            )),
            Self::CloudToken => Some(t(
                "Tokens travel only over SSL/TLS. With a token command Cryo asks your cloud CLI for a fresh token on every connect.",
            )),
            Self::Kerberos => Some(t(
                "Uses the ticket in your Kerberos cache. Run kinit before connecting.",
            )),
            Self::Windows => Some(t("Signs in as the current Windows account through SSPI.")),
            Self::Certificate => Some(t(
                "Authenticates with the client certificate configured under SSL/TLS.",
            )),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SshAuth {
    Password,
    Key,
    Agent,
}

impl SshAuth {
    pub(crate) const ALL: [Self; 3] = [Self::Password, Self::Key, Self::Agent];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Password => t("Password"),
            Self::Key => t("Private key"),
            Self::Agent => t("Agent"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ColorTag {
    None,
    Red,
    Amber,
    Green,
    Blue,
    Violet,
    Gray,
}

impl ColorTag {
    pub(crate) const ALL: [Self; 7] = [
        Self::None,
        Self::Red,
        Self::Amber,
        Self::Green,
        Self::Blue,
        Self::Violet,
        Self::Gray,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::None => "No color",
            Self::Red => "Red",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
            Self::Gray => "Gray",
        }
    }

    pub(crate) const fn color(self) -> Option<Color> {
        match self {
            Self::None => None,
            Self::Red => Some(Color::Danger),
            Self::Amber => Some(Color::Warning),
            Self::Green => Some(Color::Success),
            Self::Blue => Some(Color::Info),
            Self::Violet => Some(Color::Accent),
            Self::Gray => Some(Color::Muted),
        }
    }
}

pub(crate) const DEFAULT_SSH_PORT: &str = "22";

pub(crate) const TIMEOUTS: [(Field, &str, &str); 3] = [
    (Field::ConnectTimeout, "10", "Connect timeout"),
    (Field::QueryTimeout, "60", "Query timeout"),
    (Field::Keepalive, "30", "Keepalive"),
];

pub(crate) fn timeout_default(field: Field) -> &'static str {
    TIMEOUTS
        .iter()
        .find(|(candidate, _, _)| *candidate == field)
        .map_or("", |(_, default, _)| default)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Field {
    Name,
    Host,
    Port,
    Socket,
    Url,
    Database,
    Schema,
    AuthDatabase,
    ReplicaSet,
    Datacenter,
    File,
    User,
    Password,
    CaCert,
    ClientCert,
    ClientKey,
    SshHost,
    SshPort,
    SshUser,
    SshPassword,
    SshKey,
    SshPassphrase,
    JumpHost,
    ConnectTimeout,
    QueryTimeout,
    Keepalive,
    AppName,
    StartupSql,
    TokenCommand,
}

impl Field {
    pub(crate) const ALL: [Self; 29] = [
        Self::Name,
        Self::Host,
        Self::Port,
        Self::Socket,
        Self::Url,
        Self::Database,
        Self::Schema,
        Self::AuthDatabase,
        Self::ReplicaSet,
        Self::Datacenter,
        Self::File,
        Self::User,
        Self::Password,
        Self::CaCert,
        Self::ClientCert,
        Self::ClientKey,
        Self::SshHost,
        Self::SshPort,
        Self::SshUser,
        Self::SshPassword,
        Self::SshKey,
        Self::SshPassphrase,
        Self::JumpHost,
        Self::ConnectTimeout,
        Self::QueryTimeout,
        Self::Keepalive,
        Self::AppName,
        Self::StartupSql,
        Self::TokenCommand,
    ];

    pub(crate) const fn section(self) -> Section {
        match self {
            Self::Name => Section::General,
            Self::Host
            | Self::Port
            | Self::Socket
            | Self::Url
            | Self::Database
            | Self::Schema
            | Self::AuthDatabase
            | Self::ReplicaSet
            | Self::Datacenter
            | Self::File => Section::Connection,
            Self::User | Self::Password | Self::TokenCommand => Section::Authentication,
            Self::CaCert | Self::ClientCert | Self::ClientKey => Section::Security,
            Self::SshHost
            | Self::SshPort
            | Self::SshUser
            | Self::SshPassword
            | Self::SshKey
            | Self::SshPassphrase
            | Self::JumpHost => Section::Ssh,
            Self::ConnectTimeout
            | Self::QueryTimeout
            | Self::Keepalive
            | Self::AppName
            | Self::StartupSql => Section::Options,
        }
    }

    pub(crate) const fn is_secret(self) -> bool {
        matches!(
            self,
            Self::Password | Self::SshPassword | Self::SshPassphrase
        )
    }

    pub(crate) const fn in_card(self) -> bool {
        matches!(
            self,
            Self::Name
                | Self::Host
                | Self::Port
                | Self::Socket
                | Self::Url
                | Self::File
                | Self::Database
                | Self::User
                | Self::Password
        )
    }

    pub(crate) fn build(self, input: TextInput) -> TextInput {
        let input = match self {
            Self::Name | Self::Database => input,
            Self::Host => input.placeholder("localhost"),
            Self::Port | Self::Socket | Self::File => input.mono(),
            Self::Url => input.icon(IconName::Link).mono(),
            Self::Schema => input.placeholder("public"),
            Self::AuthDatabase => input.placeholder("admin"),
            Self::ReplicaSet => input.placeholder("rs0"),
            Self::Datacenter => input.placeholder("datacenter1"),
            Self::User => input.icon(IconName::User),
            Self::Password => input
                .placeholder(t("Password"))
                .icon(IconName::Lock)
                .masked(),
            Self::CaCert => input.placeholder("/path/to/ca.pem").mono(),
            Self::ClientCert => input.placeholder("/path/to/client.crt").mono(),
            Self::ClientKey => input.placeholder("/path/to/client.key").mono(),
            Self::SshHost => input.placeholder("bastion.example.com"),
            Self::SshPort => input.placeholder(DEFAULT_SSH_PORT).mono(),
            Self::SshUser => input.placeholder("ubuntu").icon(IconName::User),
            Self::SshPassword => input
                .placeholder(t("SSH password"))
                .icon(IconName::Lock)
                .masked(),
            Self::SshKey => input.placeholder("~/.ssh/id_ed25519").mono(),
            Self::SshPassphrase => input
                .placeholder(t("Optional"))
                .icon(IconName::Lock)
                .masked(),
            Self::JumpHost => input.placeholder("user@jump.example.com:22").mono(),
            Self::ConnectTimeout | Self::QueryTimeout | Self::Keepalive => {
                input.placeholder(timeout_default(self)).mono()
            }
            Self::AppName => input.placeholder(t("Cryo")),
            Self::StartupSql => return input.mono().multiline(4),
            Self::TokenCommand => input
                .placeholder("aws rds generate-db-auth-token --hostname {host} --port {port} --username {user}")
                .mono(),
        };
        input.compact()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FormState {
    pub driver: DriverKind,
    pub environment: Environment,
    pub color: ColorTag,
    pub group: SharedString,
    pub method: Method,
    pub auth: AuthMethod,
    pub save_password: bool,
    pub ssl: bool,
    pub ssl_mode: usize,
    pub tls13: bool,
    pub trust_server_cert: bool,
    pub ssh: bool,
    pub ssh_auth: SshAuth,
    pub jump_host: bool,
    pub read_only: bool,
    pub auto_commit: bool,
    pub confirm_destructive: bool,
    pub row_limit: SharedString,
    pub timezone: SharedString,
    pub charset: SharedString,
    pub create_if_missing: bool,
    pub open_read_only: bool,
    pub oracle_sid: bool,
}

impl FormState {
    pub(crate) fn with_settings(mut self, cx: &gpui::App) -> Self {
        if let Some(settings) = cx.try_global::<settings::Settings>() {
            if settings.connections.read_only_by_default && !drivers::is_file(self.driver) {
                self.read_only = true;
            }
            if !settings.connections.confirm_destructive {
                self.confirm_destructive = false;
            }
        }
        self
    }

    pub(crate) fn new(driver: DriverKind, environment: Environment) -> Self {
        let production = environment == Environment::Production;
        Self {
            driver,
            environment,
            color: ColorTag::None,
            group: SharedString::new_static(drivers::GROUPS[0]),
            method: Method::HostPort,
            auth: drivers::auth_methods(driver)[0],
            save_password: true,
            ssl: drivers::ssl_by_default(environment),
            ssl_mode: drivers::default_ssl_mode(driver),
            tls13: false,
            trust_server_cert: false,
            ssh: false,
            ssh_auth: SshAuth::Key,
            jump_host: false,
            read_only: production,
            auto_commit: true,
            confirm_destructive: environment != Environment::Local,
            row_limit: SharedString::new_static(drivers::ROW_LIMITS[1]),
            timezone: SharedString::new_static(drivers::TIMEZONES[0]),
            charset: SharedString::new_static(drivers::CHARSETS[0]),
            create_if_missing: false,
            open_read_only: false,
            oracle_sid: false,
        }
    }
}
