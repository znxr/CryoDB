#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DriverKind {
    Postgres,
    MySql,
    MariaDb,
    Sqlite,
    SqlServer,
    Oracle,
    CockroachDb,
    ClickHouse,
    DuckDb,
    MongoDb,
    Redis,
    Cassandra,
    Elasticsearch,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DriverFamily {
    Relational,
    Analytical,
    Document,
    KeyValue,
    WideColumn,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum QueryLanguage {
    Sql,
    MongoQuery,
    RedisCommands,
    Cql,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConnectionField {
    Host,
    Port,
    User,
    Password,
    Database,
    File,
    Keyspace,
    DatabaseIndex,
}

#[derive(Debug)]
pub struct DriverInfo {
    pub name: &'static str,
    pub initials: &'static str,
    pub family: DriverFamily,
    pub language: QueryLanguage,
    pub default_port: Option<u16>,
    pub default_database: &'static str,
    pub brand: u32,
    pub scheme: &'static str,
    pub fields: &'static [ConnectionField],
}

const NETWORK: &[ConnectionField] = &[
    ConnectionField::Host,
    ConnectionField::Port,
    ConnectionField::User,
    ConnectionField::Password,
    ConnectionField::Database,
];

const EMBEDDED: &[ConnectionField] = &[ConnectionField::File];

const KEY_VALUE: &[ConnectionField] = &[
    ConnectionField::Host,
    ConnectionField::Port,
    ConnectionField::User,
    ConnectionField::Password,
    ConnectionField::DatabaseIndex,
];

const WIDE_COLUMN: &[ConnectionField] = &[
    ConnectionField::Host,
    ConnectionField::Port,
    ConnectionField::User,
    ConnectionField::Password,
    ConnectionField::Keyspace,
];

macro_rules! driver {
    ($name:literal, $initials:literal, $family:ident, $language:ident, $port:expr, $database:literal, $brand:literal, $scheme:literal, $fields:ident) => {
        DriverInfo {
            name: $name,
            initials: $initials,
            family: DriverFamily::$family,
            language: QueryLanguage::$language,
            default_port: $port,
            default_database: $database,
            brand: $brand,
            scheme: $scheme,
            fields: $fields,
        }
    };
}

const POSTGRES: DriverInfo = driver!(
    "PostgreSQL",
    "PG",
    Relational,
    Sql,
    Some(5432),
    "postgres",
    0x6ca0f0,
    "postgresql",
    NETWORK
);
const MYSQL: DriverInfo = driver!(
    "MySQL",
    "MY",
    Relational,
    Sql,
    Some(3306),
    "mysql",
    0xf0a04b,
    "mysql",
    NETWORK
);
const MARIADB: DriverInfo = driver!(
    "MariaDB",
    "MA",
    Relational,
    Sql,
    Some(3306),
    "mysql",
    0xc9a27e,
    "mariadb",
    NETWORK
);
const SQLITE: DriverInfo = driver!(
    "SQLite", "SL", Relational, Sql, None, "main", 0x5bc0de, "sqlite", EMBEDDED
);
const SQL_SERVER: DriverInfo = driver!(
    "SQL Server",
    "MS",
    Relational,
    Sql,
    Some(1433),
    "master",
    0xe5636e,
    "sqlserver",
    NETWORK
);
const ORACLE: DriverInfo = driver!(
    "Oracle",
    "OR",
    Relational,
    Sql,
    Some(1521),
    "ORCL",
    0xf2735a,
    "oracle",
    NETWORK
);
const COCKROACH: DriverInfo = driver!(
    "CockroachDB",
    "CR",
    Relational,
    Sql,
    Some(26257),
    "defaultdb",
    0x8f7df5,
    "postgresql",
    NETWORK
);
const CLICKHOUSE: DriverInfo = driver!(
    "ClickHouse",
    "CH",
    Analytical,
    Sql,
    Some(8123),
    "default",
    0xf5d547,
    "clickhouse",
    NETWORK
);
const DUCKDB: DriverInfo = driver!(
    "DuckDB", "DK", Analytical, Sql, None, "memory", 0xa3d977, "duckdb", EMBEDDED
);
const MONGODB: DriverInfo = driver!(
    "MongoDB",
    "MG",
    Document,
    MongoQuery,
    Some(27017),
    "admin",
    0x5fcb6f,
    "mongodb",
    NETWORK
);
const REDIS: DriverInfo = driver!(
    "Redis",
    "RD",
    KeyValue,
    RedisCommands,
    Some(6379),
    "0",
    0xf05a50,
    "redis",
    KEY_VALUE
);
const CASSANDRA: DriverInfo = driver!(
    "Cassandra",
    "CS",
    WideColumn,
    Cql,
    Some(9042),
    "system",
    0xe07bb5,
    "cassandra",
    WIDE_COLUMN
);

const ELASTICSEARCH: DriverInfo = driver!(
    "Elasticsearch",
    "ES",
    Document,
    Sql,
    Some(9200),
    "",
    0xf2c94c,
    "elasticsearch",
    NETWORK
);

impl DriverKind {
    pub const ALL: [Self; 13] = [
        Self::Postgres,
        Self::MySql,
        Self::MariaDb,
        Self::Sqlite,
        Self::SqlServer,
        Self::Oracle,
        Self::CockroachDb,
        Self::ClickHouse,
        Self::DuckDb,
        Self::MongoDb,
        Self::Redis,
        Self::Cassandra,
        Self::Elasticsearch,
    ];

    pub const fn info(self) -> &'static DriverInfo {
        match self {
            Self::Postgres => &POSTGRES,
            Self::MySql => &MYSQL,
            Self::MariaDb => &MARIADB,
            Self::Sqlite => &SQLITE,
            Self::SqlServer => &SQL_SERVER,
            Self::Oracle => &ORACLE,
            Self::CockroachDb => &COCKROACH,
            Self::ClickHouse => &CLICKHOUSE,
            Self::DuckDb => &DUCKDB,
            Self::MongoDb => &MONGODB,
            Self::Redis => &REDIS,
            Self::Cassandra => &CASSANDRA,
            Self::Elasticsearch => &ELASTICSEARCH,
        }
    }

    pub const fn name(self) -> &'static str {
        self.info().name
    }

    pub const fn full_sql(self) -> bool {
        matches!(self.info().language, QueryLanguage::Sql) && !matches!(self, Self::Elasticsearch)
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::MySql => "mysql",
            Self::MariaDb => "mariadb",
            Self::Sqlite => "sqlite",
            Self::SqlServer => "sqlserver",
            Self::Oracle => "oracle",
            Self::CockroachDb => "cockroach",
            Self::ClickHouse => "clickhouse",
            Self::DuckDb => "duckdb",
            Self::MongoDb => "mongodb",
            Self::Redis => "redis",
            Self::Cassandra => "cassandra",
            Self::Elasticsearch => "elasticsearch",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        let slug = match slug.as_str() {
            "postgresql" | "pg" => "postgres",
            "cockroachdb" => "cockroach",
            "mssql" => "sqlserver",
            "mongo" => "mongodb",
            other => other,
        };
        Self::ALL.into_iter().find(|driver| driver.slug() == slug)
    }

    pub const fn initials(self) -> &'static str {
        self.info().initials
    }

    pub const fn family(self) -> DriverFamily {
        self.info().family
    }

    pub const fn brand(self) -> u32 {
        self.info().brand
    }
}

impl DriverFamily {
    pub const ALL: [Self; 5] = [
        Self::Relational,
        Self::Analytical,
        Self::Document,
        Self::KeyValue,
        Self::WideColumn,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Relational => "Relational",
            Self::Analytical => "Analytical",
            Self::Document => "Document",
            Self::KeyValue => "Key-value",
            Self::WideColumn => "Wide-column",
        }
    }

    pub fn drivers(self) -> impl Iterator<Item = DriverKind> {
        DriverKind::ALL
            .into_iter()
            .filter(move |driver| driver.family() == self)
    }
}

impl QueryLanguage {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sql => "SQL",
            Self::MongoQuery => "MQL",
            Self::RedisCommands => "Redis",
            Self::Cql => "CQL",
        }
    }
}

impl ConnectionField {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Host => "Host",
            Self::Port => "Port",
            Self::User => "User",
            Self::Password => "Password",
            Self::Database => "Database",
            Self::File => "Database file",
            Self::Keyspace => "Keyspace",
            Self::DatabaseIndex => "Database index",
        }
    }

    pub const fn is_secret(self) -> bool {
        matches!(self, Self::Password)
    }
}
