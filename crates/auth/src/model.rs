use domain::{DriverKind, Environment};
use gpui::SharedString;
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

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::Connection => "Connection method",
            Self::Authentication => "Authentication",
            Self::Security => "SSL / TLS",
            Self::Ssh => "SSH tunnel",
            Self::Options => "Session & timeouts",
            Self::Advanced => "Driver parameters",
            Self::General => "Group & color",
        }
    }

    pub(crate) const fn short(self) -> &'static str {
        match self {
            Self::Connection => "Method",
            Self::Authentication => "Auth",
            Self::Security => "SSL",
            Self::Ssh => "SSH",
            Self::Options => "Timeouts",
            Self::Advanced => "Parameters",
            Self::General => "Group",
        }
    }

    pub(crate) const fn hint_rank(self) -> usize {
        match self {
            Self::Security => 0,
            Self::Ssh => 1,
            Self::Options => 2,
            Self::Advanced => 3,
            Self::Authentication => 4,
            Self::Connection => 5,
            Self::General => 6,
        }
    }

    pub(crate) const fn icon(self) -> IconName {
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

    pub(crate) const fn key(self) -> &'static str {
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
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::HostPort => "Host & port",
            Self::Socket => "Socket",
            Self::Url => "Connection URL",
        }
    }

    pub(crate) const fn icon(self) -> IconName {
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
            (Self::Password, DriverKind::SqlServer) => "SQL Server authentication",
            (Self::Password, DriverKind::MongoDb) => "Username & password (SCRAM)",
            (Self::Password, DriverKind::Redis) => "Password / ACL user",
            (Self::Password, _) => "Username & password",
            (Self::NoAuth, _) => "No authentication",
            (Self::CloudToken, DriverKind::SqlServer) => "Microsoft Entra ID token",
            (Self::CloudToken, DriverKind::MongoDb) => "AWS IAM",
            (Self::CloudToken, _) => "IAM / cloud token",
            (Self::Kerberos, _) => "Kerberos / GSSAPI",
            (Self::Windows, _) => "Windows integrated",
            (Self::Ldap, _) => "LDAP",
            (Self::Certificate, DriverKind::MongoDb) => "X.509 certificate",
            (Self::Certificate, DriverKind::Oracle) => "Oracle Wallet",
            (Self::Certificate, _) => "Client certificate",
        }
    }

    pub(crate) const fn short(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::NoAuth => "No auth",
            Self::CloudToken => "IAM token",
            Self::Kerberos => "Kerberos",
            Self::Windows => "Windows",
            Self::Ldap => "LDAP",
            Self::Certificate => "Certificate",
        }
    }

    pub(crate) const fn uses_user(self) -> bool {
        matches!(
            self,
            Self::Password | Self::CloudToken | Self::Kerberos | Self::Ldap
        )
    }

    pub(crate) const fn uses_secret(self) -> bool {
        matches!(self, Self::Password | Self::CloudToken | Self::Ldap)
    }

    pub(crate) const fn user_label(self) -> &'static str {
        match self {
            Self::Kerberos => "Principal",
            _ => "User",
        }
    }

    pub(crate) const fn secret_label(self) -> &'static str {
        match self {
            Self::CloudToken => "Token",
            _ => "Password",
        }
    }

    pub(crate) const fn note(self) -> Option<&'static str> {
        match self {
            Self::Password | Self::Ldap => None,
            Self::NoAuth => {
                Some("Cryo connects without credentials. Only use this on trusted networks.")
            }
            Self::CloudToken => Some(
                "Tokens are short-lived, so Cryo asks the cloud CLI for a new one on every connect.",
            ),
            Self::Kerberos => {
                Some("Uses the ticket in your Kerberos cache. Run kinit before connecting.")
            }
            Self::Windows => Some("Signs in as the current Windows account through SSPI."),
            Self::Certificate => {
                Some("Authenticates with the client certificate configured under SSL / TLS.")
            }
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

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::Key => "Private key",
            Self::Agent => "Agent",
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

    pub(crate) const fn label(self) -> &'static str {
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

pub(crate) const ENVIRONMENTS: [Environment; 4] = [
    Environment::Production,
    Environment::Staging,
    Environment::Development,
    Environment::Local,
];

pub(crate) const fn environment_name(environment: Environment) -> &'static str {
    match environment {
        Environment::Production => "Production",
        Environment::Staging => "Staging",
        Environment::Development => "Development",
        Environment::Local => "Local",
    }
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
}

impl Field {
    pub(crate) const ALL: [Self; 28] = [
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
            Self::User | Self::Password => Section::Authentication,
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
            Self::Name => input.placeholder("My PostgreSQL"),
            Self::Host => input.placeholder("localhost"),
            Self::Port => input.placeholder("5432").mono(),
            Self::Socket => input.placeholder("/var/run/postgresql").mono(),
            Self::Url => input
                .placeholder("postgresql://user@host:5432/database")
                .icon(IconName::Link)
                .mono(),
            Self::Database => input.placeholder("postgres"),
            Self::Schema => input.placeholder("public"),
            Self::AuthDatabase => input.placeholder("admin"),
            Self::ReplicaSet => input.placeholder("rs0"),
            Self::Datacenter => input.placeholder("datacenter1"),
            Self::File => input.placeholder("~/data/app.db").mono(),
            Self::User => input.placeholder("postgres").icon(IconName::User),
            Self::Password => input.placeholder("Password").icon(IconName::Lock).masked(),
            Self::CaCert => input.placeholder("~/.postgresql/root.crt").mono(),
            Self::ClientCert => input.placeholder("~/.postgresql/client.crt").mono(),
            Self::ClientKey => input.placeholder("~/.postgresql/client.key").mono(),
            Self::SshHost => input.placeholder("bastion.example.com"),
            Self::SshPort => input.placeholder("22").mono(),
            Self::SshUser => input.placeholder("ubuntu").icon(IconName::User),
            Self::SshPassword => input
                .placeholder("SSH password")
                .icon(IconName::Lock)
                .masked(),
            Self::SshKey => input.placeholder("~/.ssh/id_ed25519").mono(),
            Self::SshPassphrase => input.placeholder("Optional").icon(IconName::Lock).masked(),
            Self::JumpHost => input.placeholder("user@jump.example.com:22").mono(),
            Self::ConnectTimeout => input.placeholder("10").mono(),
            Self::QueryTimeout => input.placeholder("0").mono(),
            Self::Keepalive => input.placeholder("30").mono(),
            Self::AppName => input.placeholder("Cryo"),
            Self::StartupSql => {
                return input
                    .placeholder("SET search_path TO public;")
                    .mono()
                    .multiline(4);
            }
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
    pub ask_every_time: bool,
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
    pub(crate) fn new(driver: DriverKind, environment: Environment) -> Self {
        let production = environment == Environment::Production;
        Self {
            driver,
            environment,
            color: ColorTag::None,
            group: SharedString::new_static(drivers::default_group(environment)),
            method: Method::HostPort,
            auth: drivers::auth_methods(driver)[0],
            save_password: true,
            ask_every_time: false,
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
