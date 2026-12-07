use std::{cell::Cell, sync::Arc};

use crate::{
    Connection, ConnectionId, ConnectionProfile, ConnectionStatus, DriverKind, Environment,
    ObjectId, ObjectKind, SchemaObject,
};

struct Builder {
    next: Cell<u32>,
}

impl Builder {
    fn new() -> Self {
        Self { next: Cell::new(0) }
    }

    fn object(
        &self,
        kind: ObjectKind,
        name: &str,
        detail: Option<&str>,
        children: Vec<SchemaObject>,
    ) -> SchemaObject {
        let id = self.next.get() + 1;
        self.next.set(id);
        SchemaObject {
            id: ObjectId(id),
            kind,
            name: name.into(),
            detail: detail.map(Into::into),
            children,
        }
    }

    fn database(&self, name: &str, children: Vec<SchemaObject>) -> SchemaObject {
        self.object(ObjectKind::Database, name, None, children)
    }

    fn schema(&self, name: &str, children: Vec<SchemaObject>) -> SchemaObject {
        self.object(ObjectKind::Schema, name, None, children)
    }

    fn group(&self, name: &str, children: Vec<SchemaObject>) -> SchemaObject {
        let count = children.len().to_string();
        self.object(ObjectKind::Group, name, Some(&count), children)
    }

    fn columns(&self, columns: &[(&str, &str)]) -> Vec<SchemaObject> {
        columns
            .iter()
            .enumerate()
            .map(|(ix, (name, ty))| {
                let kind = if ix == 0 {
                    ObjectKind::PrimaryKey
                } else {
                    ObjectKind::Column
                };
                self.object(kind, name, Some(ty), Vec::new())
            })
            .collect()
    }

    fn table(&self, name: &str, rows: &str, columns: &[(&str, &str)]) -> SchemaObject {
        self.object(ObjectKind::Table, name, Some(rows), self.columns(columns))
    }

    fn view(&self, kind: ObjectKind, name: &str, columns: &[(&str, &str)]) -> SchemaObject {
        self.object(kind, name, None, self.columns(columns))
    }

    fn leaf(&self, kind: ObjectKind, name: &str, detail: &str) -> SchemaObject {
        self.object(kind, name, Some(detail), Vec::new())
    }
}

const USERS: &[(&str, &str)] = &[
    ("id", "int8"),
    ("email", "text"),
    ("full_name", "text"),
    ("country", "text"),
    ("plan", "plan_tier"),
    ("mrr", "numeric"),
    ("active", "bool"),
    ("created_at", "timestamptz"),
    ("last_seen_at", "timestamptz"),
    ("metadata", "jsonb"),
];

const ORDERS: &[(&str, &str)] = &[
    ("id", "int8"),
    ("user_id", "int8"),
    ("status", "order_status"),
    ("total", "numeric"),
    ("currency", "char(3)"),
    ("items", "int4"),
    ("placed_at", "timestamptz"),
    ("shipped_at", "timestamptz"),
];

const EVENTS: &[(&str, &str)] = &[
    ("ts", "DateTime64"),
    ("event", "LowCardinality(String)"),
    ("user_id", "UInt64"),
    ("path", "String"),
    ("duration_ms", "UInt32"),
    ("country", "FixedString(2)"),
    ("session_id", "UUID"),
];

pub fn connections() -> Vec<Connection> {
    let b = Builder::new();

    let connections = vec![
        Connection {
            id: ConnectionId(1),
            name: "Production · Core".into(),
            driver: DriverKind::Postgres,
            endpoint: "core-db.prod.internal:5432".into(),
            user: Some("app_readonly".into()),
            server_version: "PostgreSQL 16.4".into(),
            environment: Environment::Production,
            status: ConnectionStatus::Connected,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![
                b.database(
                    "cryo_core",
                    vec![
                        b.schema(
                            "public",
                            vec![
                                b.group(
                                    "Tables",
                                    vec![
                                        b.table("users", "12.4k", USERS),
                                        b.table("orders", "184k", ORDERS),
                                        b.table(
                                            "order_items",
                                            "612k",
                                            &[
                                                ("id", "int8"),
                                                ("order_id", "int8"),
                                                ("product_id", "int8"),
                                                ("quantity", "int4"),
                                                ("unit_price", "numeric"),
                                            ],
                                        ),
                                        b.table(
                                            "products",
                                            "2.1k",
                                            &[
                                                ("id", "int8"),
                                                ("sku", "text"),
                                                ("name", "text"),
                                                ("price", "numeric"),
                                                ("stock", "int4"),
                                            ],
                                        ),
                                        b.table(
                                            "invoices",
                                            "96k",
                                            &[
                                                ("id", "uuid"),
                                                ("order_id", "int8"),
                                                ("issued_at", "timestamptz"),
                                                ("amount", "numeric"),
                                            ],
                                        ),
                                        b.table(
                                            "sessions",
                                            "1.3M",
                                            &[
                                                ("id", "uuid"),
                                                ("user_id", "int8"),
                                                ("expires_at", "timestamptz"),
                                            ],
                                        ),
                                    ],
                                ),
                                b.group(
                                    "Views",
                                    vec![
                                        b.view(
                                            ObjectKind::View,
                                            "active_subscriptions",
                                            &[("user_id", "int8"), ("plan", "plan_tier")],
                                        ),
                                        b.view(
                                            ObjectKind::View,
                                            "revenue_by_month",
                                            &[("month", "date"), ("revenue", "numeric")],
                                        ),
                                        b.view(
                                            ObjectKind::MaterializedView,
                                            "daily_metrics",
                                            &[("day", "date"), ("signups", "int8")],
                                        ),
                                    ],
                                ),
                                b.group(
                                    "Functions",
                                    vec![
                                        b.leaf(ObjectKind::Function, "calculate_mrr", "(uuid)"),
                                        b.leaf(ObjectKind::Function, "refresh_metrics", "()"),
                                        b.leaf(ObjectKind::Function, "soft_delete_user", "(int8)"),
                                    ],
                                ),
                                b.group(
                                    "Sequences",
                                    vec![
                                        b.leaf(ObjectKind::Sequence, "users_id_seq", "int8"),
                                        b.leaf(ObjectKind::Sequence, "orders_id_seq", "int8"),
                                    ],
                                ),
                            ],
                        ),
                        b.schema(
                            "analytics",
                            vec![b.group(
                                "Tables",
                                vec![
                                    b.table(
                                        "funnels",
                                        "340",
                                        &[("id", "int4"), ("name", "text"), ("steps", "jsonb")],
                                    ),
                                    b.table(
                                        "experiments",
                                        "58",
                                        &[("id", "int4"), ("key", "text"), ("variant", "text")],
                                    ),
                                ],
                            )],
                        ),
                    ],
                ),
                b.database("postgres", Vec::new()),
            ],
        },
        Connection {
            id: ConnectionId(2),
            name: "Analytics Warehouse".into(),
            driver: DriverKind::ClickHouse,
            endpoint: "ch.warehouse.internal:8123".into(),
            user: Some("analyst".into()),
            server_version: "ClickHouse 24.8".into(),
            environment: Environment::Production,
            status: ConnectionStatus::Connected,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![b.database(
                "analytics",
                vec![
                    b.table("events", "2.8B", EVENTS),
                    b.table(
                        "pageviews",
                        "940M",
                        &[
                            ("ts", "DateTime"),
                            ("path", "String"),
                            ("referrer", "String"),
                        ],
                    ),
                    b.view(
                        ObjectKind::MaterializedView,
                        "hourly_rollup",
                        &[("hour", "DateTime"), ("events", "UInt64")],
                    ),
                ],
            )],
        },
        Connection {
            id: ConnectionId(3),
            name: "Staging · Billing".into(),
            driver: DriverKind::MySql,
            endpoint: "billing.staging.internal:3306".into(),
            user: Some("billing_dev".into()),
            server_version: "MySQL 8.4.2".into(),
            environment: Environment::Staging,
            status: ConnectionStatus::Connected,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![b.database(
                "billing",
                vec![
                    b.group(
                        "Tables",
                        vec![
                            b.table(
                                "accounts",
                                "8.2k",
                                &[("id", "bigint"), ("owner", "varchar")],
                            ),
                            b.table("charges", "77k", &[("id", "bigint"), ("amount", "decimal")]),
                            b.table("refunds", "1.9k", &[("id", "bigint"), ("reason", "text")]),
                            b.table("payouts", "640", &[("id", "bigint"), ("status", "enum")]),
                        ],
                    ),
                    b.group(
                        "Views",
                        vec![b.view(
                            ObjectKind::View,
                            "v_balances",
                            &[("account_id", "bigint"), ("balance", "decimal")],
                        )],
                    ),
                ],
            )],
        },
        Connection {
            id: ConnectionId(4),
            name: "Catalog Documents".into(),
            driver: DriverKind::MongoDb,
            endpoint: "mongo.dev.internal:27017".into(),
            user: Some("catalog".into()),
            server_version: "MongoDB 7.0".into(),
            environment: Environment::Development,
            status: ConnectionStatus::Disconnected,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![b.database(
                "catalog",
                vec![
                    b.leaf(ObjectKind::Collection, "products", "21k docs"),
                    b.leaf(ObjectKind::Collection, "reviews", "380k docs"),
                    b.leaf(ObjectKind::Collection, "inventory", "21k docs"),
                ],
            )],
        },
        Connection {
            id: ConnectionId(5),
            name: "Cache · Sessions".into(),
            driver: DriverKind::Redis,
            endpoint: "redis.prod.internal:6379".into(),
            user: None,
            server_version: "Redis 7.2".into(),
            environment: Environment::Production,
            status: ConnectionStatus::Connecting,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![b.database(
                "db0",
                vec![
                    b.leaf(ObjectKind::Key, "session:*", "hash"),
                    b.leaf(ObjectKind::Key, "rate_limit:*", "string"),
                    b.leaf(ObjectKind::Key, "feature_flags", "set"),
                    b.leaf(ObjectKind::Key, "queue:emails", "list"),
                ],
            )],
        },
        Connection {
            id: ConnectionId(6),
            name: "Events Lake".into(),
            driver: DriverKind::DuckDb,
            endpoint: "~/lake/events.duckdb".into(),
            user: None,
            server_version: "DuckDB 1.1".into(),
            environment: Environment::Local,
            status: ConnectionStatus::Connected,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![b.database(
                "main",
                vec![
                    b.table(
                        "raw_events",
                        "48M",
                        &[("ts", "TIMESTAMP"), ("payload", "JSON")],
                    ),
                    b.table("daily", "1.2k", &[("day", "DATE"), ("count", "BIGINT")]),
                ],
            )],
        },
        Connection {
            id: ConnectionId(7),
            name: "Playground".into(),
            driver: DriverKind::Sqlite,
            endpoint: "~/data/playground.db".into(),
            user: None,
            server_version: "SQLite 3.46".into(),
            environment: Environment::Local,
            status: ConnectionStatus::Connected,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: vec![
                b.table("notes", "42", &[("id", "INTEGER"), ("body", "TEXT")]),
                b.table("tags", "9", &[("id", "INTEGER"), ("label", "TEXT")]),
            ],
        },
        Connection {
            id: ConnectionId(8),
            name: "Legacy ERP".into(),
            driver: DriverKind::SqlServer,
            endpoint: "erp-sql01.corp:1433".into(),
            user: Some("erp_reader".into()),
            server_version: "SQL Server 2019".into(),
            environment: Environment::Production,
            status: ConnectionStatus::Failed,
            profile: Default::default(),
            read_only: false,
            database: None,
            error: None,
            demo: true,
            objects: Vec::new(),
        },
    ];
    connections.into_iter().map(with_profile).collect()
}

fn with_profile(mut connection: Connection) -> Connection {
    let mut profile = ConnectionProfile::new(connection.name.as_ref(), connection.driver);
    profile.environment = connection.environment;
    profile.user = connection.user.as_deref().unwrap_or_default().to_string();
    if profile.is_file_based() {
        profile.file = connection.endpoint.to_string();
    } else {
        let (host, port) = connection
            .endpoint
            .rsplit_once(':')
            .unwrap_or((connection.endpoint.as_ref(), ""));
        profile.host = host.to_string();
        profile.port = port.parse().ok();
    }
    connection.profile = Arc::new(profile);
    connection
}
