use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{
    StorageError,
    connection::{StoredConnection, drivers, environments},
    storage::Storage,
};

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 2_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExternalApp {
    Dbeaver,
    DataGrip,
    TablePlus,
}

impl ExternalApp {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Dbeaver => "DBeaver",
            Self::DataGrip => "DataGrip",
            Self::TablePlus => "TablePlus",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalConnections {
    pub app: ExternalApp,
    pub connections: Vec<StoredConnection>,
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalImportReport {
    pub added: usize,
    pub existing: usize,
    pub skipped: Vec<String>,
}

struct Endpoint {
    driver: &'static str,
    host: String,
    port: Option<u16>,
    database: String,
    file: String,
}

fn driver_for(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);
    Some(if has("postgres") || has("pgsql") || has("redshift") {
        drivers::POSTGRES
    } else if has("maria") {
        drivers::MARIADB
    } else if has("mysql") {
        drivers::MYSQL
    } else if has("sqlite") {
        drivers::SQLITE
    } else if has("sqlserver") || has("mssql") || has("sql server") || has("azure") {
        drivers::SQL_SERVER
    } else if has("oracle") {
        drivers::ORACLE
    } else if has("cockroach") {
        drivers::COCKROACH
    } else if has("clickhouse") {
        drivers::CLICKHOUSE
    } else if has("duckdb") {
        drivers::DUCKDB
    } else if has("mongo") {
        drivers::MONGODB
    } else if has("redis") {
        drivers::REDIS
    } else if has("cassandra") {
        drivers::CASSANDRA
    } else {
        return None;
    })
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn host_port(authority: &str) -> (String, Option<u16>) {
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let first = authority.split(',').next().unwrap_or(authority);
    if let Some(rest) = first.strip_prefix('[')
        && let Some((host, tail)) = rest.split_once(']')
    {
        return (
            host.to_string(),
            tail.strip_prefix(':').and_then(|port| port.parse().ok()),
        );
    }
    match first.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => {
            (host.to_string(), port.parse().ok())
        }
        _ => (first.to_string(), None),
    }
}

fn parse_jdbc(url: &str) -> Option<Endpoint> {
    let rest = url.trim().strip_prefix("jdbc:")?;
    let (scheme, tail) = rest.split_once(':')?;
    let driver = driver_for(scheme)?;
    let endpoint = |host: String, port: Option<u16>, database: &str| Endpoint {
        driver,
        host: clean(&host),
        port,
        database: clean(database),
        file: String::new(),
    };
    if drivers::is_file_based(driver) {
        let file = tail.split('?').next().unwrap_or(tail);
        if file.is_empty() || file.starts_with(":memory") {
            return None;
        }
        return Some(Endpoint {
            driver,
            host: String::new(),
            port: None,
            database: String::new(),
            file: clean(file),
        });
    }
    if driver == drivers::ORACLE {
        let target = tail.split_once('@')?.1.trim_start_matches("//");
        let (authority, service) = match target.split_once('/') {
            Some((authority, service)) => (authority.to_string(), service.to_string()),
            None => {
                let mut parts = target.splitn(3, ':');
                let host = parts.next()?;
                let port = parts.next().unwrap_or_default();
                (
                    format!("{host}:{port}"),
                    parts.next().unwrap_or_default().to_string(),
                )
            }
        };
        let (host, port) = host_port(&authority);
        return Some(endpoint(
            host,
            port,
            service.split('?').next().unwrap_or_default(),
        ));
    }
    let tail = tail.strip_prefix("//")?;
    if driver == drivers::SQL_SERVER {
        let mut parts = tail.split(';');
        let (server, port) = host_port(parts.next()?);
        let host = server.split('\\').next().unwrap_or_default().to_string();
        let database = parts
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| {
                key.eq_ignore_ascii_case("databaseName") || key.eq_ignore_ascii_case("database")
            })
            .map(|(_, value)| value.to_string())
            .unwrap_or_default();
        return Some(endpoint(host, port, &database));
    }
    let (authority, path) = tail.split_once('/').unwrap_or((tail, ""));
    let (host, port) = host_port(authority.split('?').next().unwrap_or(authority));
    let database = path.split(['?', ';']).next().unwrap_or_default();
    Some(endpoint(host, port, database))
}

fn environment_for(label: &str) -> &'static str {
    let lower = label.to_ascii_lowercase();
    if lower.contains("prod") {
        environments::PRODUCTION
    } else if lower.contains("stag") || lower.contains("test") || lower.contains("uat") {
        environments::STAGING
    } else if lower.contains("local") {
        environments::LOCAL
    } else {
        environments::DEVELOPMENT
    }
}

fn finish(mut connection: StoredConnection, endpoint: Endpoint) -> Option<StoredConnection> {
    connection.driver = endpoint.driver.to_string();
    if drivers::is_file_based(endpoint.driver) {
        if endpoint.file.is_empty() {
            return None;
        }
        connection.file = endpoint.file;
        connection.auth_method = String::from("none");
    } else {
        if endpoint.host.is_empty() {
            return None;
        }
        connection.host = endpoint.host;
        connection.port = endpoint.port;
        connection.database = endpoint.database;
    }
    if connection.name.is_empty() {
        connection.name = if connection.host.is_empty() {
            connection.file.clone()
        } else {
            connection.host.clone()
        };
    }
    Some(connection)
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn parse_dbeaver(text: &str) -> Option<ExternalConnections> {
    let root: Value = serde_json::from_str(text).ok()?;
    let entries = root.get("connections")?.as_object()?;
    let mut out = ExternalConnections {
        app: ExternalApp::Dbeaver,
        connections: Vec::new(),
        skipped: Vec::new(),
    };
    for (id, entry) in entries.iter().take(MAX_CONNECTIONS) {
        let name = clean(text_of(entry, "name"));
        let label = if name.is_empty() {
            id.clone()
        } else {
            name.clone()
        };
        let config = entry.get("configuration").cloned().unwrap_or(Value::Null);
        let provider = format!(
            "{} {}",
            text_of(entry, "provider"),
            text_of(entry, "driver")
        );
        let from_url = parse_jdbc(text_of(&config, "url"));
        let endpoint = match (driver_for(&provider), from_url) {
            (Some(driver), from_url) => {
                let host = clean(text_of(&config, "host"));
                let database = clean(text_of(&config, "database"));
                let port = config.get("port").and_then(|port| match port {
                    Value::String(port) => port.trim().parse().ok(),
                    Value::Number(port) => port.as_u64().and_then(|port| u16::try_from(port).ok()),
                    _ => None,
                });
                let file_based = drivers::is_file_based(driver);
                Some(Endpoint {
                    driver,
                    host: if host.is_empty() {
                        from_url
                            .as_ref()
                            .map(|url| url.host.clone())
                            .unwrap_or_default()
                    } else {
                        host
                    },
                    port: port.or(from_url.as_ref().and_then(|url| url.port)),
                    database: if file_based {
                        String::new()
                    } else if database.is_empty() {
                        from_url
                            .as_ref()
                            .map(|url| url.database.clone())
                            .unwrap_or_default()
                    } else {
                        database.clone()
                    },
                    file: if !file_based {
                        String::new()
                    } else if database.is_empty() {
                        from_url.map(|url| url.file).unwrap_or_default()
                    } else {
                        database
                    },
                })
            }
            (None, from_url) => from_url,
        };
        let mut connection = StoredConnection::new(name, "");
        connection.user = clean(text_of(&config, "user"));
        connection.environment = environment_for(text_of(&config, "type")).to_string();
        connection.read_only = entry
            .get("read-only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let folder = clean(text_of(entry, "folder"));
        connection.group = (!folder.is_empty()).then_some(folder);
        if let Some(ssh) = config
            .get("handlers")
            .and_then(|handlers| handlers.get("ssh_tunnel"))
            .filter(|ssh| ssh.get("enabled").and_then(Value::as_bool).unwrap_or(false))
        {
            let properties = ssh.get("properties").cloned().unwrap_or(Value::Null);
            connection.ssh.enabled = true;
            connection.ssh.host = clean(text_of(&properties, "host"));
            connection.ssh.user = clean(text_of(ssh, "user"));
            if let Some(port) = properties.get("port").and_then(Value::as_u64) {
                connection.ssh.port = u16::try_from(port).unwrap_or(22);
            }
            let key = clean(text_of(&properties, "keyPath"));
            connection.ssh.auth = String::from(if key.is_empty() { "password" } else { "key" });
            connection.ssh.key_path = key;
        }
        match endpoint.and_then(|endpoint| finish(connection, endpoint)) {
            Some(connection) => out.connections.push(connection),
            None => out.skipped.push(label),
        }
    }
    Some(out)
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let end = tag[start..].find('"')? + start;
    Some(unescape(&tag[start..end]))
}

fn element<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&format!("</{name}>"))? + start;
    Some(&block[start..end])
}

fn parse_datagrip(text: &str) -> Option<ExternalConnections> {
    if !text.contains("<data-source ") {
        return None;
    }
    let mut out = ExternalConnections {
        app: ExternalApp::DataGrip,
        connections: Vec::new(),
        skipped: Vec::new(),
    };
    for block in text.split("<data-source ").skip(1).take(MAX_CONNECTIONS) {
        let block = block.split("</data-source>").next().unwrap_or(block);
        let tag = format!(" {}", block.split('>').next().unwrap_or_default());
        let name = clean(&attribute(&tag, "name").unwrap_or_default());
        let url = element(block, "jdbc-url").map(unescape).unwrap_or_default();
        let mut connection = StoredConnection::new(name.clone(), "");
        connection.user = clean(
            &element(block, "user-name")
                .map(unescape)
                .unwrap_or_default(),
        );
        connection.environment = environment_for(&name).to_string();
        connection.read_only = attribute(&tag, "read-only").as_deref() == Some("true");
        match parse_jdbc(&url).and_then(|endpoint| finish(connection, endpoint)) {
            Some(connection) => out.connections.push(connection),
            None => out.skipped.push(if name.is_empty() { url } else { name }),
        }
    }
    Some(out)
}

fn plist_entries(dict: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut rest = dict;
    while let Some(start) = rest.find("<key>") {
        let after = &rest[start + 5..];
        let Some(end) = after.find("</key>") else {
            break;
        };
        let key = unescape(&after[..end]);
        let tail = after[end + 6..].trim_start();
        let value = if tail.starts_with("<true/>") {
            String::from("true")
        } else if tail.starts_with("<false/>") {
            String::from("false")
        } else {
            ["string", "integer"]
                .iter()
                .find_map(|kind| {
                    tail.strip_prefix(&format!("<{kind}>"))
                        .and_then(|value| value.split(&format!("</{kind}>")).next())
                })
                .map(unescape)
                .unwrap_or_default()
        };
        entries.push((key, value));
        rest = &after[end + 6..];
    }
    entries
}

fn parse_tableplus(text: &str) -> Option<ExternalConnections> {
    if !text.contains("<plist") || !text.contains("<key>Driver</key>") {
        return None;
    }
    let mut out = ExternalConnections {
        app: ExternalApp::TablePlus,
        connections: Vec::new(),
        skipped: Vec::new(),
    };
    for dict in text.split("<dict>").skip(1).take(MAX_CONNECTIONS) {
        let dict = dict.split("</dict>").next().unwrap_or(dict);
        let entries = plist_entries(dict);
        let get = |key: &str| {
            entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| clean(value))
                .unwrap_or_default()
        };
        let name = get("ConnectionName");
        let Some(driver) = driver_for(&get("Driver")) else {
            if !get("Driver").is_empty() {
                out.skipped.push(name);
            }
            continue;
        };
        let mut connection = StoredConnection::new(name.clone(), "");
        connection.user = get("DatabaseUser");
        connection.environment = environment_for(&get("Enviroment")).to_string();
        if get("isOverSSH") == "true" {
            connection.ssh.enabled = true;
            connection.ssh.host = get("ServerAddress");
            connection.ssh.user = get("ServerUser");
            connection.ssh.port = get("ServerPort").parse().unwrap_or(22);
            let uses_key = get("isUsePrivateKey") == "true";
            connection.ssh.auth = String::from(if uses_key { "key" } else { "password" });
        }
        let endpoint = Endpoint {
            driver,
            host: get("DatabaseHost"),
            port: get("DatabasePort").parse().ok(),
            database: get("DatabaseName"),
            file: get("DatabasePath"),
        };
        match finish(connection, endpoint) {
            Some(connection) => out.connections.push(connection),
            None => out.skipped.push(name),
        }
    }
    Some(out)
}

pub fn parse_external(text: &str) -> Result<ExternalConnections, String> {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    let parsed = if trimmed.starts_with('{') {
        parse_dbeaver(trimmed)
    } else {
        parse_tableplus(trimmed).or_else(|| parse_datagrip(trimmed))
    };
    parsed.ok_or_else(|| {
        String::from(
            "This is not a DBeaver data-sources.json, a DataGrip dataSources.xml or a TablePlus Connections.plist.",
        )
    })
}

pub fn read_external(path: &Path) -> Result<ExternalConnections, String> {
    let size = std::fs::metadata(path)
        .map_err(|error| format!("Could not read the file: {error}"))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(String::from(
            "The file is too large to be a connections file.",
        ));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("Could not read the file: {error}"))?;
    parse_external(&text)
}

pub fn external_locations(home: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![
        home.join(".local/share/DBeaverData/workspace6/General/.dbeaver/data-sources.json"),
        home.join("Library/DBeaverData/workspace6/General/.dbeaver/data-sources.json"),
        home.join("AppData/Roaming/DBeaverData/workspace6/General/.dbeaver/data-sources.json"),
        home.join("Library/Application Support/com.tinyapp.TablePlus/Data/Connections.plist"),
    ];
    for base in [
        home.join(".config/JetBrains"),
        home.join("Library/Application Support/JetBrains"),
        home.join("AppData/Roaming/JetBrains"),
    ] {
        let Ok(products) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut products: Vec<PathBuf> = products
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("DataGrip"))
            })
            .collect();
        products.sort();
        if let Some(latest) = products.pop() {
            candidates.push(latest.join("projects/default/.idea/dataSources.xml"));
        }
    }
    candidates.retain(|path| path.is_file());
    candidates
}

impl Storage {
    pub fn import_external(
        &self,
        found: &ExternalConnections,
    ) -> Result<ExternalImportReport, StorageError> {
        let mut report = ExternalImportReport {
            skipped: found.skipped.clone(),
            ..ExternalImportReport::default()
        };
        self.update_connections(|book| {
            for connection in &found.connections {
                if book.find_by_identity(&connection.identity()).is_some() {
                    report.existing += 1;
                } else {
                    book.insert(connection.clone());
                    report.added += 1;
                }
            }
        })?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DBEAVER: &str = r#"{
      "folders": {},
      "connections": {
        "postgres-jdbc-1": {
          "provider": "postgresql", "driver": "postgres-jdbc", "name": "Shop prod",
          "save-password": true, "read-only": true, "folder": "Work",
          "configuration": {
            "host": "db.internal", "port": "5433", "database": "shop",
            "url": "jdbc:postgresql://db.internal:5433/shop", "type": "prod", "user": "ada",
            "handlers": {"ssh_tunnel": {"type": "TUNNEL", "enabled": true, "user": "jump",
              "properties": {"host": "bastion", "port": 2222, "keyPath": "/home/a/.ssh/id"}}}
          }
        },
        "sqlite_jdbc-2": {
          "provider": "sqlite", "driver": "sqlite_jdbc", "name": "Local file",
          "configuration": {"database": "/data/app.db", "url": "jdbc:sqlite:/data/app.db"}
        },
        "generic-3": {
          "provider": "generic", "driver": "h2", "name": "H2",
          "configuration": {"url": "jdbc:h2:mem:test"}
        },
        "mysql8-4": {
          "provider": "mysql", "driver": "mysql8", "name": "",
          "configuration": {"url": "jdbc:mysql://10.0.0.5/crm?useSSL=false"}
        }
      }
    }"#;

    #[test]
    fn dbeaver_connections_keep_their_endpoint_folder_and_tunnel() {
        let found = parse_external(DBEAVER).unwrap();
        assert_eq!(found.app, ExternalApp::Dbeaver);
        assert_eq!(found.skipped, ["H2"]);
        assert_eq!(found.connections.len(), 3);
        let shop = found
            .connections
            .iter()
            .find(|connection| connection.name == "Shop prod")
            .unwrap();
        assert_eq!(shop.driver, drivers::POSTGRES);
        assert_eq!((shop.host.as_str(), shop.port), ("db.internal", Some(5433)));
        assert_eq!(
            (shop.database.as_str(), shop.user.as_str()),
            ("shop", "ada")
        );
        assert_eq!(shop.environment, environments::PRODUCTION);
        assert!(shop.read_only);
        assert_eq!(shop.group.as_deref(), Some("Work"));
        assert!(shop.ssh.enabled);
        assert_eq!((shop.ssh.host.as_str(), shop.ssh.port), ("bastion", 2222));
        assert_eq!(shop.ssh.auth, "key");
        let file = found
            .connections
            .iter()
            .find(|connection| connection.driver == drivers::SQLITE)
            .unwrap();
        assert_eq!(file.file, "/data/app.db");
        assert_eq!(file.auth_method, "none");
        let crm = found
            .connections
            .iter()
            .find(|connection| connection.driver == drivers::MYSQL)
            .unwrap();
        assert_eq!(
            (crm.host.as_str(), crm.database.as_str()),
            ("10.0.0.5", "crm")
        );
        assert_eq!(crm.name, "10.0.0.5");
    }

    #[test]
    fn datagrip_sources_are_read_from_their_jdbc_urls() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
    <data-source source="LOCAL" name="shop@localhost &amp; co" uuid="1" read-only="true">
      <driver-ref>postgresql</driver-ref>
      <jdbc-url>jdbc:postgresql://localhost:5432/shop?ssl=true&amp;x=1</jdbc-url>
      <user-name>ada</user-name>
    </data-source>
    <data-source source="LOCAL" name="reports" uuid="2">
      <jdbc-url>jdbc:sqlserver://sql.internal\INST:1444;databaseName=reports;encrypt=true</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="legacy" uuid="3">
      <jdbc-url>jdbc:oracle:thin:@ora.internal:1521:ORCL</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="odd" uuid="4">
      <jdbc-url>jdbc:h2:mem:x</jdbc-url>
    </data-source>
  </component>
</project>"#;
        let found = parse_external(xml).unwrap();
        assert_eq!(found.app, ExternalApp::DataGrip);
        assert_eq!(found.skipped, ["odd"]);
        let shop = &found.connections[0];
        assert_eq!(shop.name, "shop@localhost & co");
        assert_eq!((shop.host.as_str(), shop.port), ("localhost", Some(5432)));
        assert_eq!(
            (shop.database.as_str(), shop.user.as_str()),
            ("shop", "ada")
        );
        assert!(shop.read_only);
        let reports = &found.connections[1];
        assert_eq!(reports.driver, drivers::SQL_SERVER);
        assert_eq!(
            (reports.host.as_str(), reports.port),
            ("sql.internal", Some(1444))
        );
        assert_eq!(reports.database, "reports");
        let legacy = &found.connections[2];
        assert_eq!(legacy.driver, drivers::ORACLE);
        assert_eq!(
            (legacy.host.as_str(), legacy.port),
            ("ora.internal", Some(1521))
        );
        assert_eq!(legacy.database, "ORCL");
    }

    #[test]
    fn tableplus_plists_are_read_and_other_files_are_refused() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array>
<dict>
  <key>ConnectionName</key><string>Staging DB</string>
  <key>Driver</key><string>MySQL</string>
  <key>DatabaseHost</key><string>10.1.1.1</string>
  <key>DatabasePort</key><string>3307</string>
  <key>DatabaseUser</key><string>root</string>
  <key>DatabaseName</key><string>app</string>
  <key>Enviroment</key><string>staging</string>
  <key>isOverSSH</key><true/>
  <key>ServerAddress</key><string>jump.example</string>
  <key>ServerPort</key><string>22</string>
  <key>ServerUser</key><string>deploy</string>
  <key>isUsePrivateKey</key><false/>
</dict>
<dict>
  <key>ConnectionName</key><string>File</string>
  <key>Driver</key><string>SQLite</string>
  <key>DatabasePath</key><string>/tmp/a.sqlite</string>
</dict>
</array></plist>"#;
        let found = parse_external(plist).unwrap();
        assert_eq!(found.app, ExternalApp::TablePlus);
        assert_eq!(found.connections.len(), 2);
        let staging = &found.connections[0];
        assert_eq!(staging.driver, drivers::MYSQL);
        assert_eq!(
            (staging.host.as_str(), staging.port),
            ("10.1.1.1", Some(3307))
        );
        assert_eq!(staging.environment, environments::STAGING);
        assert!(staging.ssh.enabled);
        assert_eq!(staging.ssh.auth, "password");
        assert_eq!(found.connections[1].file, "/tmp/a.sqlite");
        assert!(parse_external("just some text").is_err());
        assert!(parse_external("{\"other\": 1}").is_err());
        let ipv6 = parse_jdbc("jdbc:postgresql://[::1]:5433/db").unwrap();
        assert_eq!((ipv6.host.as_str(), ipv6.port), ("::1", Some(5433)));
        assert!(parse_jdbc("jdbc:sqlite::memory:").is_none());
        assert_eq!(clean("a\nb\u{0}"), "ab");
    }
}
