use domain::{ConnectionField, DriverKind, Environment, QueryLanguage};
use ui::t;

use crate::model::{AuthMethod, Method};

pub(crate) const GROUPS: [&str; 3] = ["Ungrouped", "Analytics", "Personal"];

pub(crate) const ROW_LIMITS: [&str; 5] = ["100", "500", "1,000", "5,000", "No limit"];

pub(crate) const TIMEZONES: [&str; 6] = [
    "Server default",
    "UTC",
    "Local time",
    "America/New_York",
    "Europe/London",
    "Asia/Tokyo",
];

pub(crate) const CHARSETS: [&str; 5] = ["utf8mb4", "utf8mb3", "latin1", "ascii", "binary"];

pub(crate) const TLS_VERSIONS: [&str; 2] = ["TLS 1.2", "TLS 1.3"];

pub(crate) fn is_file(driver: DriverKind) -> bool {
    driver.info().fields.contains(&ConnectionField::File)
}

pub(crate) fn database_field(driver: DriverKind) -> Option<ConnectionField> {
    driver.info().fields.iter().copied().find(|field| {
        matches!(
            field,
            ConnectionField::Database | ConnectionField::Keyspace | ConnectionField::DatabaseIndex
        )
    })
}

pub(crate) fn methods(driver: DriverKind) -> &'static [Method] {
    match driver {
        DriverKind::Postgres
        | DriverKind::MySql
        | DriverKind::MariaDb
        | DriverKind::MongoDb
        | DriverKind::Redis => &[Method::HostPort, Method::Socket, Method::Url],
        DriverKind::Sqlite | DriverKind::DuckDb => &[],
        _ => &[Method::HostPort, Method::Url],
    }
}

pub(crate) fn auth_methods(driver: DriverKind) -> &'static [AuthMethod] {
    use AuthMethod::*;
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => {
            &[Password, NoAuth, CloudToken, Ldap, Certificate]
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            &[Password, NoAuth, CloudToken, Ldap, Certificate]
        }
        DriverKind::SqlServer => &[Password, CloudToken],
        DriverKind::Oracle => &[Password],
        DriverKind::ClickHouse => &[Password, NoAuth, Ldap],
        DriverKind::MongoDb => &[Password, NoAuth, Certificate],
        DriverKind::Redis => &[Password, NoAuth, CloudToken],
        DriverKind::Cassandra | DriverKind::Elasticsearch => &[Password, NoAuth],
        DriverKind::Sqlite | DriverKind::DuckDb => &[NoAuth],
    }
}

pub(crate) fn ssl_modes(driver: DriverKind) -> &'static [&'static str] {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => &[
            "disable",
            "allow",
            "prefer",
            "require",
            "verify-ca",
            "verify-full",
        ],
        DriverKind::MySql | DriverKind::MariaDb => &[
            "DISABLED",
            "PREFERRED",
            "REQUIRED",
            "VERIFY_CA",
            "VERIFY_IDENTITY",
        ],
        DriverKind::SqlServer => &["Encrypt=optional", "Encrypt=mandatory", "Encrypt=strict"],
        DriverKind::Oracle => &["TCPS", "TCPS + verify DN"],
        DriverKind::MongoDb => &["tls=true", "tlsAllowInvalidHostnames", "tlsInsecure"],
        _ => &["verify-full", "verify-ca", "no-verify"],
    }
}

pub(crate) fn default_ssl_mode(driver: DriverKind) -> usize {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => 3,
        DriverKind::MySql | DriverKind::MariaDb => 2,
        DriverKind::SqlServer => 1,
        _ => 0,
    }
}

pub(crate) fn ssl_param(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => "sslmode",
        DriverKind::MySql | DriverKind::MariaDb => "ssl-mode",
        DriverKind::SqlServer => "encrypt",
        DriverKind::MongoDb => "tls",
        DriverKind::ClickHouse => "secure",
        _ => "ssl",
    }
}

pub(crate) fn ssl_by_default(environment: Environment) -> bool {
    matches!(environment, Environment::Production | Environment::Staging)
}

pub(crate) fn default_user(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Postgres => "postgres",
        DriverKind::CockroachDb | DriverKind::MySql | DriverKind::MariaDb => "root",
        DriverKind::SqlServer => "sa",
        DriverKind::Oracle => "system",
        DriverKind::ClickHouse => "default",
        DriverKind::Cassandra => "cassandra",
        DriverKind::Elasticsearch => "elastic",
        DriverKind::MongoDb | DriverKind::Redis | DriverKind::Sqlite | DriverKind::DuckDb => "",
    }
}

pub(crate) fn socket_placeholder(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::MySql | DriverKind::MariaDb => "/var/run/mysqld/mysqld.sock",
        DriverKind::MongoDb => "/tmp/mongodb-27017.sock",
        DriverKind::Redis => "/var/run/redis/redis-server.sock",
        _ => "/var/run/postgresql",
    }
}

pub(crate) fn file_placeholder(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::DuckDb => "~/data/analytics.duckdb",
        _ => "~/data/app.db",
    }
}

pub(crate) fn has_schema(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::Postgres | DriverKind::CockroachDb)
}

pub(crate) fn has_app_name(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::Postgres | DriverKind::CockroachDb)
}

pub(crate) fn has_charset(driver: DriverKind) -> bool {
    matches!(driver, DriverKind::MySql | DriverKind::MariaDb)
}

pub(crate) fn startup_placeholder(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => "SET search_path TO public;",
        DriverKind::MySql | DriverKind::MariaDb => "SET time_zone = '+00:00';",
        DriverKind::SqlServer => "SET NOCOUNT ON;",
        DriverKind::Oracle => "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD';",
        DriverKind::ClickHouse => "SET max_threads = 8;",
        DriverKind::Sqlite => "PRAGMA foreign_keys = ON;",
        DriverKind::DuckDb => t("INSTALL httpfs; LOAD httpfs;"),
        DriverKind::MongoDb => "db.runCommand({ ping: 1 })",
        DriverKind::Redis => t("CLIENT SETNAME cryo"),
        DriverKind::Cassandra => "CONSISTENCY LOCAL_QUORUM;",
        DriverKind::Elasticsearch => "SHOW TABLES;",
    }
}

pub(crate) fn startup_label(driver: DriverKind) -> &'static str {
    match driver.info().language {
        QueryLanguage::Sql => t("Startup SQL"),
        QueryLanguage::Cql => t("Startup CQL"),
        QueryLanguage::MongoQuery | QueryLanguage::RedisCommands => t("Startup commands"),
    }
}
