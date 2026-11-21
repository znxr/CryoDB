pub struct Parts<'a> {
    pub scheme: &'a str,
    pub credentials: Option<&'a str>,
    pub host_and_rest: &'a str,
    pub query: &'a str,
}

pub fn parts(url: &str) -> Option<Parts<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    let (location, query) = match rest.find('?') {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let authority_end = location.find('/').unwrap_or(location.len());
    let authority = &location[..authority_end];
    match authority.rfind('@') {
        Some(at) => Some(Parts {
            scheme,
            credentials: Some(&authority[..at]),
            host_and_rest: &location[at + 1..],
            query,
        }),
        None => Some(Parts {
            scheme,
            credentials: None,
            host_and_rest: location,
            query,
        }),
    }
}

pub const SECRET_KEYS: &[&str] = &[
    "password", "pass", "pwd", "secret", "token", "api_key", "apikey",
];

pub fn secret_key(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    SECRET_KEYS.contains(&key.as_str()) || key.ends_with("password") || key.ends_with("secret")
}

pub fn redact(url: &str) -> String {
    let Some(parts) = parts(url) else {
        return url.to_string();
    };
    let user = parts
        .credentials
        .map(|credentials| credentials.split(':').next().unwrap_or_default());
    let query = match parts.query.strip_prefix('?') {
        Some(params) => {
            let redacted: Vec<String> = params
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((key, _))
                        if secret_key(key) || key.to_ascii_lowercase().contains("key") =>
                    {
                        format!("{key}=***")
                    }
                    _ => pair.to_string(),
                })
                .collect();
            format!("?{}", redacted.join("&"))
        }
        None => String::new(),
    };
    match user {
        Some(user) => format!("{}://{user}@{}{query}", parts.scheme, parts.host_and_rest),
        None => format!("{}://{}{query}", parts.scheme, parts.host_and_rest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_follows_the_same_rules_as_the_connection() {
        assert_eq!(redact("postgres://me:pa#ss@db/app"), "postgres://me@db/app");
        assert_eq!(
            redact("postgres://me:s%40c@db:5432/app?sslmode=require"),
            "postgres://me@db:5432/app?sslmode=require"
        );
        assert_eq!(redact("mysql://db/app"), "mysql://db/app");
        assert_eq!(
            redact("clickhouse://db:8123/app?user=me&password=x&sslkey=k"),
            "clickhouse://db:8123/app?user=me&password=***&sslkey=***"
        );
        assert_eq!(redact("not a url"), "not a url");
    }
}
