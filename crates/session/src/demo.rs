use i18n::t;
use std::{
    fmt::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use chrono::{Duration as Days, NaiveDate};
use db::{CancelToken, Client, ConnectParams, DbError, ExecuteOptions};
use domain::{ConnectionId, ConnectionProfile, DriverKind, Environment};
use futures::lock::Mutex;

pub const DEMO_ID_BASE: u32 = 1 << 30;
pub const DEMO_FILE: &str = "cryo-demo.sqlite";
pub const DEMO_DIR: &str = "demo";
pub const DEMO_USERS: usize = 120;
pub const DEMO_PRODUCTS: usize = 24;
pub const DEMO_ORDERS: usize = 900;

static BUILD_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub fn is_demo_id(id: ConnectionId) -> bool {
    id.0 >= DEMO_ID_BASE
}

pub fn database_path(config_dir: &Path) -> PathBuf {
    config_dir.join(DEMO_DIR).join(DEMO_FILE)
}

pub fn profiles(path: &Path) -> Vec<(ConnectionId, ConnectionProfile)> {
    let file = path.display().to_string();
    let mut shop = ConnectionProfile::new(t("Demo shop"), DriverKind::Sqlite);
    shop.file = file.clone();
    shop.environment = Environment::Development;
    shop.group = Some(String::from(t("Demo")));
    shop.tags = vec![String::from("demo")];
    let mut replica = ConnectionProfile::new(t("Demo shop (read-only)"), DriverKind::Sqlite);
    replica.file = file;
    replica.environment = Environment::Production;
    replica.read_only = true;
    replica.group = Some(String::from(t("Demo")));
    replica.tags = vec![String::from("demo")];
    vec![
        (ConnectionId(DEMO_ID_BASE), shop),
        (ConnectionId(DEMO_ID_BASE + 1), replica),
    ]
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const FIRST: &[&str] = &[
    "Ana", "Ben", "Carla", "Diego", "Elena", "Farid", "Grace", "Hugo", "Iris", "Jonas", "Kenji",
    "Lucia", "Mateo", "Nora", "Omar", "Priya", "Quinn", "Rosa", "Sven", "Tara", "Uma", "Victor",
    "Wen", "Yara", "Zoe",
];
const LAST: &[&str] = &[
    "Alvarez", "Berg", "Chen", "Dubois", "Eriksen", "Fischer", "Garcia", "Haddad", "Ito", "Jensen",
    "Kowalski", "Lopez", "Moreau", "Nakamura", "Okafor", "Petrov", "Rossi", "Silva", "Tanaka",
    "Weber",
];
const COUNTRIES: &[&str] = &["US", "ES", "DE", "FR", "GB", "JP", "BR", "MX", "IN", "CA"];
const PLANS: &[&str] = &["free", "free", "free", "pro", "pro", "team"];
const STATUSES: &[&str] = &[
    "delivered",
    "delivered",
    "delivered",
    "delivered",
    "shipped",
    "shipped",
    "paid",
    "pending",
    "cancelled",
    "refunded",
];
const PRODUCTS: &[(&str, &str, i64)] = &[
    ("Mechanical keyboard", "Peripherals", 12_900),
    ("Wireless mouse", "Peripherals", 4_900),
    ("4K monitor", "Displays", 38_900),
    ("Portable monitor", "Displays", 21_900),
    ("USB-C dock", "Accessories", 15_900),
    ("Laptop stand", "Accessories", 5_125),
    ("Noise-cancelling headphones", "Audio", 29_900),
    ("Studio microphone", "Audio", 13_400),
    ("Webcam 1080p", "Video", 7_900),
    ("Webcam 4K", "Video", 16_900),
    ("Desk lamp", "Office", 3_900),
    ("Standing desk", "Office", 54_900),
    ("Ergonomic chair", "Office", 42_000),
    ("Cable organizer", "Accessories", 1_500),
    ("External SSD 1TB", "Storage", 11_900),
    ("External SSD 2TB", "Storage", 18_900),
    ("NAS enclosure", "Storage", 32_900),
    ("Wi-Fi router", "Networking", 17_900),
    ("Mesh node", "Networking", 12_900),
    ("Ethernet switch", "Networking", 6_900),
    ("Smart plug", "Home", 1_900),
    ("Bluetooth speaker", "Audio", 8_900),
    ("Drawing tablet", "Peripherals", 24_900),
    ("Trackpad", "Peripherals", 12_900),
];

type Order = (
    usize,
    usize,
    usize,
    i64,
    &'static str,
    NaiveDate,
    usize,
    usize,
);

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

const SCHEMA: &str = "
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    country TEXT NOT NULL,
    plan TEXT NOT NULL DEFAULT 'free' CHECK (plan IN ('free', 'pro', 'team')),
    created_at TEXT NOT NULL,
    updated_at TEXT
);
CREATE TABLE products (
    id INTEGER PRIMARY KEY,
    sku TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    category TEXT NOT NULL,
    price_cents INTEGER NOT NULL CHECK (price_cents > 0),
    stock INTEGER NOT NULL DEFAULT 0 CHECK (stock >= 0)
);
CREATE TABLE orders (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    product_id INTEGER NOT NULL REFERENCES products (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    total_cents INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'paid', 'shipped', 'delivered', 'cancelled', 'refunded')),
    ordered_at TEXT NOT NULL
);
CREATE INDEX idx_orders_user_id ON orders (user_id);
CREATE INDEX idx_orders_ordered_at ON orders (ordered_at);
CREATE INDEX idx_products_category ON products (category);
CREATE TRIGGER orders_touch_user AFTER INSERT ON orders
BEGIN
    UPDATE users SET updated_at = NEW.ordered_at WHERE id = NEW.user_id;
END;
CREATE VIEW customer_revenue AS
SELECT
    u.id,
    u.name,
    u.email,
    u.country,
    u.plan,
    COUNT(o.id) AS orders,
    COALESCE(SUM(o.total_cents), 0) / 100.0 AS revenue
FROM users AS u
LEFT JOIN orders AS o ON o.user_id = u.id AND o.status NOT IN ('cancelled', 'refunded')
GROUP BY u.id;
";

pub fn script() -> String {
    let mut rng = Lcg(0x00c0_ffee_d00d);
    let start = NaiveDate::from_ymd_opt(2025, 1, 6).unwrap_or_default();
    let last = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap_or_default();
    let mut sql = String::from(SCHEMA);

    let mut user_days = Vec::with_capacity(DEMO_USERS);
    sql.push_str("INSERT INTO users (id, email, name, country, plan, created_at) VALUES\n");
    for id in 1..=DEMO_USERS {
        let first = rng.pick(FIRST);
        let last_name = rng.pick(LAST);
        let day = (id as i64 * 4) + rng.below(4) as i64;
        user_days.push(day);
        let created = start + Days::days(day);
        let email = format!(
            "{}.{}{id}@example.com",
            first.to_lowercase(),
            last_name.to_lowercase()
        );
        let separator = if id == DEMO_USERS { ";\n" } else { ",\n" };
        let _ = write!(
            sql,
            "({id}, {}, {}, {}, {}, {}){separator}",
            quote(&email),
            quote(&format!("{first} {last_name}")),
            quote(rng.pick(COUNTRIES)),
            quote(rng.pick(PLANS)),
            quote(&format!(
                "{} {:02}:{:02}:00",
                created.format("%Y-%m-%d"),
                8 + rng.below(12),
                rng.below(60)
            )),
        );
    }

    sql.push_str("INSERT INTO products (id, sku, name, category, price_cents, stock) VALUES\n");
    for (index, (name, category, price)) in PRODUCTS.iter().enumerate().take(DEMO_PRODUCTS) {
        let id = index + 1;
        let separator = if id == DEMO_PRODUCTS { ";\n" } else { ",\n" };
        let _ = write!(
            sql,
            "({id}, {}, {}, {}, {price}, {}){separator}",
            quote(&format!("SKU-{:04}", 1000 + id * 7)),
            quote(name),
            quote(category),
            rng.below(400),
        );
    }

    let span = last.signed_duration_since(start).num_days();
    let mut orders: Vec<Order> = Vec::with_capacity(DEMO_ORDERS);
    for _ in 0..DEMO_ORDERS {
        let user = 1 + rng.below(DEMO_USERS);
        let product = 1 + rng.below(DEMO_PRODUCTS);
        let quantity = 1 + rng.below(3) + usize::from(rng.below(6) == 0);
        let earliest = user_days[user - 1];
        let offset = earliest + rng.below((span - earliest).max(1) as usize) as i64;
        let date = start + Days::days(offset.min(span));
        let price = PRODUCTS[product - 1].2;
        orders.push((
            user,
            product,
            quantity,
            price * quantity as i64,
            rng.pick(STATUSES),
            date,
            rng.below(24),
            rng.below(60),
        ));
    }
    orders.sort_by_key(|order| (order.5, order.6, order.7));
    sql.push_str(
        "INSERT INTO orders (id, user_id, product_id, quantity, total_cents, status, ordered_at) VALUES\n",
    );
    for (index, (user, product, quantity, total, status, date, hour, minute)) in
        orders.iter().enumerate()
    {
        let id = index + 1;
        let separator = if id == DEMO_ORDERS { ";\n" } else { ",\n" };
        let _ = write!(
            sql,
            "({id}, {user}, {product}, {quantity}, {total}, {}, {}){separator}",
            quote(status),
            quote(&format!(
                "{} {hour:02}:{minute:02}:00",
                date.format("%Y-%m-%d")
            )),
        );
    }
    sql.push_str("ANALYZE;\n");
    sql
}

pub async fn ensure_database(path: &Path) -> Result<(), DbError> {
    let _guard = BUILD_LOCK.lock().await;
    if path.is_file() {
        return Ok(());
    }
    let io = |error: std::io::Error| DbError::Other(error.to_string());
    let partial = path.with_extension("sqlite.partial");
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", partial.display()));
    }
    db::create_sqlite_file(&partial).await?;
    let built = build(&partial).await;
    if let Err(error) = built {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    std::fs::rename(&partial, path).map_err(io)
}

async fn build(path: &Path) -> Result<(), DbError> {
    let mut params = ConnectParams::sqlite(path);
    params
        .options
        .push((String::from("journal_mode"), String::from("DELETE")));
    let client = Client::connect(params).await?;
    let options = ExecuteOptions {
        row_limit: None,
        collect_warnings: false,
        ..ExecuteOptions::default()
    };
    let outcomes = client.execute(&script(), options, CancelToken::new()).await;
    client.close().await;
    let outcomes = outcomes?;
    match outcomes.iter().find_map(|outcome| outcome.error()) {
        Some(error) => Err(error.clone()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cryo-session-demo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn script_is_deterministic() {
        assert_eq!(script(), script());
        assert!(script().contains("CREATE TRIGGER orders_touch_user"));
    }

    #[test]
    fn demo_database_is_real_sqlite() {
        let dir = temp_dir("build");
        let path = database_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        runtime::block_on(async {
            ensure_database(&path).await.unwrap();
            ensure_database(&path).await.unwrap();
            let client = Client::connect(ConnectParams::sqlite(&path)).await.unwrap();
            let outcomes = client
                .execute(
                    "SELECT COUNT(*) FROM users; SELECT COUNT(*) FROM orders; SELECT COUNT(*) FROM customer_revenue; SELECT COUNT(*) FROM users WHERE updated_at IS NOT NULL",
                    ExecuteOptions::read_only(),
                    CancelToken::new(),
                )
                .await
                .unwrap();
            let counts: Vec<String> = outcomes
                .iter()
                .map(|outcome| format!("{:?}", outcome.rows().unwrap().cell(0, 0).unwrap()))
                .collect();
            assert!(counts[0].contains("120"), "{counts:?}");
            assert!(counts[1].contains("900"), "{counts:?}");
            assert!(counts[2].contains("120"), "{counts:?}");
            assert!(!counts[3].contains("(0)"), "{counts:?}");
            let catalog = client.catalog(None).await.unwrap();
            let names = format!("{catalog:?}");
            for name in ["users", "orders", "products", "customer_revenue"] {
                assert!(names.contains(name), "{name} missing");
            }
            let structure = client.structure("main", "orders").await.unwrap();
            assert!(!structure.indexes.is_empty());
            assert!(!structure.triggers.is_empty());
            assert!(!structure.foreign_keys.is_empty());
            client.close().await;
        });
        assert!(!dir.join(DEMO_DIR).join("cryo-demo.sqlite.partial").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
