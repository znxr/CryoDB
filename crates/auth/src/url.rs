use domain::DriverKind;

use crate::{drivers, model::Method};

pub(crate) const MASK: &str = "••••";

pub(crate) struct UrlParts<'a> {
    pub driver: DriverKind,
    pub scheme: &'a str,
    pub method: Method,
    pub host: &'a str,
    pub port: &'a str,
    pub socket: &'a str,
    pub database: &'a str,
    pub user: &'a str,
    pub has_password: bool,
    pub file: &'a str,
    pub query: Vec<(String, String)>,
}

#[derive(Default, Debug)]
pub(crate) struct Parsed {
    pub driver: Option<DriverKind>,
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: String,
    pub database: String,
    pub file: String,
    pub params: Vec<(String, String)>,
}

fn encode(value: &str) -> String {
    value.replace(' ', "%20").replace('&', "%26")
}

fn query_string(query: &[(String, String)]) -> String {
    let pairs: Vec<String> = query
        .iter()
        .filter(|(key, _)| !key.is_empty())
        .map(|(key, value)| format!("{key}={}", encode(value)))
        .collect();
    if pairs.is_empty() {
        String::new()
    } else {
        format!("?{}", pairs.join("&"))
    }
}

pub(crate) fn build(parts: &UrlParts) -> String {
    if drivers::is_file(parts.driver) {
        let path = if parts.file.is_empty() {
            drivers::file_placeholder(parts.driver)
        } else {
            parts.file
        };
        return format!("{}://{path}{}", parts.scheme, query_string(&parts.query));
    }
    let auth = match (parts.user.is_empty(), parts.has_password) {
        (true, false) => String::new(),
        (true, true) => format!(":{MASK}@"),
        (false, false) => format!("{}@", parts.user),
        (false, true) => format!("{}:{MASK}@", parts.user),
    };
    let path = if parts.database.is_empty() {
        String::new()
    } else {
        format!("/{}", parts.database)
    };
    match parts.method {
        Method::Socket => {
            let key = if drivers::has_schema(parts.driver) {
                "host"
            } else {
                "socket"
            };
            let mut query = vec![(key.to_string(), parts.socket.to_string())];
            query.extend(parts.query.iter().cloned());
            format!("{}://{auth}{path}{}", parts.scheme, query_string(&query))
        }
        Method::HostPort | Method::Url => {
            let host = if parts.host.is_empty() {
                "localhost"
            } else {
                parts.host
            };
            let port = if parts.port.is_empty() {
                String::new()
            } else {
                format!(":{}", parts.port)
            };
            format!(
                "{}://{auth}{host}{port}{path}{}",
                parts.scheme,
                query_string(&parts.query)
            )
        }
    }
}

pub(crate) fn mask(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    match authority.rsplit_once('@') {
        Some((userinfo, host)) => match userinfo.split_once(':') {
            Some((user, _)) => format!("{scheme}://{user}:{MASK}@{host}{tail}"),
            None => url.to_string(),
        },
        None => url.to_string(),
    }
}

fn scheme_driver(scheme: &str, current: DriverKind) -> Option<DriverKind> {
    Some(match scheme {
        "postgres" | "postgresql" if current == DriverKind::CockroachDb => DriverKind::CockroachDb,
        "postgres" | "postgresql" => DriverKind::Postgres,
        "cockroach" | "cockroachdb" => DriverKind::CockroachDb,
        "mysql" if current == DriverKind::MariaDb => DriverKind::MariaDb,
        "mysql" => DriverKind::MySql,
        "mariadb" => DriverKind::MariaDb,
        "sqlserver" | "mssql" => DriverKind::SqlServer,
        "oracle" => DriverKind::Oracle,
        "clickhouse" | "clickhouse+https" => DriverKind::ClickHouse,
        "mongodb" | "mongodb+srv" => DriverKind::MongoDb,
        "redis" | "rediss" => DriverKind::Redis,
        "cassandra" => DriverKind::Cassandra,
        "sqlite" | "file" => DriverKind::Sqlite,
        "duckdb" => DriverKind::DuckDb,
        _ => return None,
    })
}

fn split_host_port(hostport: &str) -> (&str, &str) {
    if let Some((host, tail)) = hostport
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    {
        return (host, tail.strip_prefix(':').unwrap_or(""));
    }
    match hostport.rsplit_once(':') {
        Some((host, port)) => (host, port),
        None => (hostport, ""),
    }
}

pub(crate) fn split_endpoint(endpoint: &str) -> (String, String) {
    match endpoint.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()) => {
            (host.to_string(), port.to_string())
        }
        _ => (endpoint.to_string(), String::new()),
    }
}

pub(crate) fn parse(text: &str, current: DriverKind) -> Result<Parsed, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Paste a connection URL first.");
    }
    let (scheme, rest) = text
        .split_once("://")
        .ok_or("Add a scheme, for example postgresql://")?;
    let driver = scheme_driver(&scheme.to_lowercase(), current)
        .ok_or("Cryo has no driver for this URL scheme.")?;
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let params = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (
                key.to_string(),
                value.replace("%20", " ").replace("%26", "&"),
            )
        })
        .collect();
    let mut parsed = Parsed {
        driver: Some(driver),
        params,
        ..Parsed::default()
    };
    if drivers::is_file(driver) {
        if rest.is_empty() {
            return Err("The URL has no database file path.");
        }
        parsed.file = rest.to_string();
        return Ok(parsed);
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (userinfo, hostport) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (user, password) = userinfo.split_once(':').unwrap_or((userinfo, ""));
    let (host, port) = split_host_port(hostport);
    if !port.is_empty() && port.parse::<u16>().is_err() {
        return Err("The port in this URL is not a number between 1 and 65535.");
    }
    let has_socket = parsed
        .params
        .iter()
        .any(|(key, _)| key == "host" || key == "socket");
    if host.is_empty() && !has_socket {
        return Err("The URL has no host name.");
    }
    parsed.user = user.to_string();
    parsed.password = password.to_string();
    parsed.host = host.to_string();
    parsed.port = port.to_string();
    parsed.database = path.trim_end_matches('/').to_string();
    Ok(parsed)
}

pub(crate) fn example(driver: DriverKind) -> String {
    let info = driver.info();
    match info.default_port {
        Some(port) => format!(
            "{}://user:password@db.example.com:{port}/{}",
            info.scheme, info.default_database
        ),
        None => format!("{}://{}", info.scheme, drivers::file_placeholder(driver)),
    }
}
