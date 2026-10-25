use domain::{ConnectionField, DriverKind, Environment, QueryLanguage};

use crate::model::{AuthMethod, Method};

pub(crate) const GROUPS: [&str; 6] = [
    "Production",
    "Staging",
    "Development",
    "Analytics",
    "Personal",
    "Ungrouped",
];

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
            &[Password, NoAuth, CloudToken, Kerberos, Ldap, Certificate]
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            &[Password, NoAuth, CloudToken, Ldap, Certificate]
        }
        DriverKind::SqlServer => &[Password, Windows, Kerberos, CloudToken],
        DriverKind::Oracle => &[Password, Kerberos, Ldap, Certificate],
        DriverKind::ClickHouse => &[Password, NoAuth, Ldap, Certificate],
        DriverKind::MongoDb => &[Password, NoAuth, CloudToken, Kerberos, Ldap, Certificate],
        DriverKind::Redis => &[Password, NoAuth, CloudToken],
        DriverKind::Cassandra => &[Password, NoAuth, Ldap, Kerberos],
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
        DriverKind::MongoDb | DriverKind::Redis | DriverKind::Sqlite | DriverKind::DuckDb => "",
    }
}

pub(crate) fn default_group(environment: Environment) -> &'static str {
    match environment {
        Environment::Production => GROUPS[0],
        Environment::Staging => GROUPS[1],
        Environment::Development => GROUPS[2],
        Environment::Local => GROUPS[4],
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

pub(crate) fn server_version(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Postgres => "PostgreSQL 16.4",
        DriverKind::MySql => "MySQL 8.0.36",
        DriverKind::MariaDb => "MariaDB 11.2.3",
        DriverKind::Sqlite => "SQLite 3.45.1",
        DriverKind::SqlServer => "SQL Server 2022 (16.0.4105)",
        DriverKind::Oracle => "Oracle Database 19c",
        DriverKind::CockroachDb => "CockroachDB v23.2.4",
        DriverKind::ClickHouse => "ClickHouse 24.3.2",
        DriverKind::DuckDb => "DuckDB v1.0.0",
        DriverKind::MongoDb => "MongoDB 7.0.8",
        DriverKind::Redis => "Redis 7.2.4",
        DriverKind::Cassandra => "Cassandra 4.1.4",
    }
}

pub(crate) fn default_params(driver: DriverKind) -> &'static [(&'static str, &'static str)] {
    match driver {
        DriverKind::Postgres => &[
            ("sslnegotiation", "postgres"),
            ("connect_timeout", "10"),
            ("options", "-c statement_timeout=30000"),
        ],
        DriverKind::CockroachDb => &[
            ("sslnegotiation", "postgres"),
            ("options", "--cluster=cryo-prod"),
            ("default_transaction_priority", "normal"),
        ],
        DriverKind::MySql => &[
            ("allowPublicKeyRetrieval", "false"),
            ("useCompression", "true"),
            ("sessionVariables", "sql_mode='STRICT_ALL_TABLES'"),
        ],
        DriverKind::MariaDb => &[
            ("useBulkStmts", "true"),
            ("useCompression", "true"),
            ("sessionVariables", "sql_mode='STRICT_ALL_TABLES'"),
        ],
        DriverKind::SqlServer => &[
            ("ApplicationIntent", "ReadWrite"),
            ("MultiSubnetFailover", "false"),
            ("PacketSize", "4096"),
        ],
        DriverKind::Oracle => &[
            ("oracle.net.CONNECT_TIMEOUT", "10000"),
            ("oracle.jdbc.ReadTimeout", "60000"),
            ("defaultRowPrefetch", "100"),
        ],
        DriverKind::ClickHouse => &[
            ("compress", "1"),
            ("max_execution_time", "60"),
            ("session_timezone", "UTC"),
        ],
        DriverKind::MongoDb => &[
            ("retryWrites", "true"),
            ("w", "majority"),
            ("appName", "Cryo"),
        ],
        DriverKind::Redis => &[
            ("protocol", "3"),
            ("client_name", "cryo"),
            ("socket_keepalive", "true"),
        ],
        DriverKind::Cassandra => &[
            ("consistency", "LOCAL_QUORUM"),
            ("page_size", "5000"),
            ("compression", "lz4"),
        ],
        DriverKind::Sqlite => &[
            ("journal_mode", "WAL"),
            ("foreign_keys", "ON"),
            ("busy_timeout", "5000"),
        ],
        DriverKind::DuckDb => &[
            ("threads", "4"),
            ("memory_limit", "2GB"),
            ("access_mode", "automatic"),
        ],
    }
}

pub(crate) fn startup_placeholder(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => "SET search_path TO public;",
        DriverKind::MySql | DriverKind::MariaDb => "SET time_zone = '+00:00';",
        DriverKind::SqlServer => "SET NOCOUNT ON;",
        DriverKind::Oracle => "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD';",
        DriverKind::ClickHouse => "SET max_threads = 8;",
        DriverKind::Sqlite => "PRAGMA foreign_keys = ON;",
        DriverKind::DuckDb => "INSTALL httpfs; LOAD httpfs;",
        DriverKind::MongoDb => "db.runCommand({ ping: 1 })",
        DriverKind::Redis => "CLIENT SETNAME cryo",
        DriverKind::Cassandra => "CONSISTENCY LOCAL_QUORUM;",
    }
}

pub(crate) fn startup_label(driver: DriverKind) -> &'static str {
    match driver.info().language {
        QueryLanguage::Sql => "Startup SQL",
        QueryLanguage::Cql => "Startup CQL",
        QueryLanguage::MongoQuery | QueryLanguage::RedisCommands => "Startup commands",
    }
}
