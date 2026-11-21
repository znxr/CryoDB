use std::io::{BufRead, IsTerminal};

use domain::DriverKind;
use serde_json::json;
use storage::{SecretKey, Storage, StoredConnection};

use crate::{
    args::{ConnectionFields, PasswordArgs, TargetArgs},
    config::CliConfig,
    error::{CliError, Kind},
    output::Printer,
    target::{find_connection, saved_connections},
};

fn driver(slug: &str) -> Result<DriverKind, CliError> {
    let slug = slug.trim().to_ascii_lowercase();
    let slug = match slug.as_str() {
        "postgresql" | "pg" => "postgres",
        "mssql" => "sqlserver",
        "mongo" => "mongodb",
        other => other,
    };
    DriverKind::from_slug(slug).ok_or_else(|| {
        CliError::usage(format!("Unknown driver \"{slug}\".")).with_hint(
            "Examples: postgres, mysql, mariadb, sqlite, duckdb, sqlserver, mongodb, redis.",
        )
    })
}

fn split_url_password(url: &str) -> Result<(String, Option<String>), CliError> {
    let Some(parts) = crate::url_text::parts(url) else {
        return Ok((url.to_string(), None));
    };
    if let Some(params) = parts.query.strip_prefix('?')
        && params.split('&').any(|pair| {
            crate::url_text::secret_key(pair.split_once('=').map_or(pair, |(key, _)| key))
        })
    {
        return Err(CliError::usage("The URL carries a secret in its query string.")
            .with_hint("Leave it out and pass it with --ask-password, --password-env or --password-stdin so it goes to the keyring."));
    }
    let Some(credentials) = parts.credentials else {
        return Ok((url.to_string(), None));
    };
    match credentials.split_once(':') {
        Some((user, password)) => Ok((
            format!(
                "{}://{user}@{}{}",
                parts.scheme, parts.host_and_rest, parts.query
            ),
            Some(percent_decode(password)).filter(|password| !password.is_empty()),
        )),
        None => Ok((url.to_string(), None)),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        if bytes[ix] == b'%'
            && let Some(hex) = text.get(ix + 1..ix + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            ix += 3;
            continue;
        }
        out.push(bytes[ix]);
        ix += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn password(args: &PasswordArgs) -> Result<Option<String>, CliError> {
    if let Some(name) = &args.password_env {
        return std::env::var(name)
            .map(Some)
            .map_err(|_| CliError::usage(format!("The environment variable {name} is not set.")));
    }
    if args.password_stdin {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|error| CliError::usage(format!("Could not read stdin: {error}")))?;
        return Ok(Some(line.trim_end_matches(['\r', '\n']).to_string()));
    }
    if args.ask_password {
        if !std::io::stdin().is_terminal() {
            return Err(CliError::usage("--ask-password needs a terminal.")
                .with_hint("Use --password-stdin or --password-env VAR in scripts."));
        }
        return rpassword::prompt_password("Password: ")
            .map(Some)
            .map_err(|error| CliError::general(format!("Could not read the password: {error}")));
    }
    Ok(args.password.clone())
}

fn apply_fields(
    connection: &mut StoredConnection,
    fields: &ConnectionFields,
    target: &TargetArgs,
) -> Result<Option<String>, CliError> {
    let mut url_password = None;
    if let Some(slug) = &fields.driver {
        connection.driver = driver(slug)?.slug().to_string();
    }
    if let Some(url) = &target.url {
        let (clean, secret) = split_url_password(url.trim())?;
        connection.url = clean;
        url_password = secret;
        if fields.driver.is_none()
            && let Ok(params) = db::ConnectParams::from_url(&connection.url)
        {
            connection.driver = params.driver.slug().to_string();
        }
    }
    if let Some(file) = &target.file {
        connection.file = std::path::absolute(file)
            .unwrap_or_else(|_| file.clone())
            .display()
            .to_string();
        if fields.driver.is_none() {
            let duck = matches!(
                file.extension().and_then(|ext| ext.to_str()),
                Some("duckdb" | "ddb")
            );
            connection.driver = if duck { "duckdb" } else { "sqlite" }.to_string();
        }
        connection.auth_method = String::from("none");
    }
    if let Some(host) = &fields.host {
        connection.host = host.trim().to_string();
    }
    if let Some(port) = fields.port {
        connection.port = Some(port);
    }
    if let Some(user) = &fields.user {
        connection.user = user.trim().to_string();
    }
    if let Some(database) = &target.database {
        connection.database = database.trim().to_string();
    }
    if let Some(mode) = &fields.tls_mode {
        connection.ssl.mode = mode.trim().replace('_', "-").to_ascii_lowercase();
    }
    if let Some(path) = &fields.tls_ca {
        connection.ssl.ca = path.display().to_string();
    }
    if let Some(path) = &fields.tls_cert {
        connection.ssl.cert = path.display().to_string();
    }
    if let Some(path) = &fields.tls_key {
        connection.ssl.key = path.display().to_string();
    }
    if let Some(environment) = &fields.environment {
        connection.environment = environment.trim().to_ascii_lowercase();
    }
    if target.read_only {
        connection.read_only = true;
    }
    if fields.writable {
        connection.read_only = false;
    }
    if fields.no_auth {
        connection.auth_method = String::from("none");
    }
    Ok(url_password)
}

fn store_password(
    storage: &Storage,
    id: u32,
    secret: Option<String>,
    printer: &Printer,
) -> Result<(), CliError> {
    let Some(secret) = secret else {
        return Ok(());
    };
    match storage.set_secret(&SecretKey::Connection(id), Some(&secret)) {
        Ok(_) => Ok(()),
        Err(error) => {
            printer.note(&format!(
                "The password was not saved ({error}). Set it in the Cryo app or pass CRYO_PASSWORD."
            ));
            Ok(())
        }
    }
}

pub fn add(
    storage: &Storage,
    printer: &Printer,
    name: &str,
    fields: &ConnectionFields,
    target: &TargetArgs,
    secret: &PasswordArgs,
) -> Result<(), CliError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CliError::usage("The connection needs a name."));
    }
    let existing = saved_connections(storage)?;
    if existing
        .iter()
        .any(|connection| connection.name.eq_ignore_ascii_case(name))
    {
        return Err(
            CliError::usage(format!("A connection named \"{name}\" already exists."))
                .with_hint("Use `cryo connections edit` to change it."),
        );
    }
    if fields.driver.is_none() && target.url.is_none() && target.file.is_none() {
        return Err(CliError::usage("Say what to connect to.").with_hint(
            "Pass --url URL, --file PATH, or --driver with --host/--port/--user/--database.",
        ));
    }
    let mut connection = StoredConnection::new(name, "postgres");
    let url_password = apply_fields(&mut connection, fields, target)?;
    let secret = password(secret)?.or(url_password);
    let id = storage
        .update_connections(|book| book.insert(connection))
        .map_err(|error| CliError::general(format!("Could not save the connection: {error}")))?;
    store_password(storage, id, secret, printer)?;
    if printer.is_json() {
        return printer.ok(json!({ "id": id, "name": name }));
    }
    printer.line(&format!("Saved \"{name}\" (id {id})."))
}

pub fn edit(
    storage: &Storage,
    printer: &Printer,
    name: &str,
    rename: Option<&str>,
    fields: &ConnectionFields,
    target: &TargetArgs,
    secret: &PasswordArgs,
) -> Result<(), CliError> {
    let connections = saved_connections(storage)?;
    let id = find_connection(&connections, name)?.id;
    if let Some(new_name) = rename.map(str::trim)
        && connections
            .iter()
            .any(|connection| connection.id != id && connection.name.eq_ignore_ascii_case(new_name))
    {
        return Err(CliError::usage(format!(
            "A connection named \"{new_name}\" already exists."
        )));
    }
    if let Some(slug) = &fields.driver {
        driver(slug)?;
    }
    let url_password = storage
        .update_connections(|book| {
            let connection = book.get_mut(id)?;
            if let Some(new_name) = rename.map(str::trim).filter(|name| !name.is_empty()) {
                connection.name = new_name.to_string();
            }
            apply_fields(connection, fields, target).ok().flatten()
        })
        .map_err(|error| CliError::general(format!("Could not save the connection: {error}")))?;
    store_password(storage, id, password(secret)?.or(url_password), printer)?;
    if printer.is_json() {
        return printer.ok(json!({ "id": id }));
    }
    printer.line(&format!("Updated connection {id}."))
}

pub fn remove(storage: &Storage, printer: &Printer, name: &str) -> Result<(), CliError> {
    let connections = saved_connections(storage)?;
    let found = find_connection(&connections, name)?;
    let (id, label) = (found.id, found.name.clone());
    let removed = storage
        .update_connections(|book| book.remove(id))
        .map_err(|error| CliError::general(format!("Could not save the connections: {error}")))?;
    if removed.is_none() {
        return Err(CliError::new(
            Kind::NotFound,
            format!("Connection {id} was already gone."),
        ));
    }
    let _ = storage.set_secret(&SecretKey::Connection(id), None);
    let _ = storage.set_secret(&SecretKey::Ssh(id), None);
    if printer.is_json() {
        return printer.ok(json!({ "removed": id }));
    }
    printer.line(&format!("Removed \"{label}\"."))
}

pub fn set_default(
    storage: &Storage,
    printer: &Printer,
    name: Option<&str>,
) -> Result<(), CliError> {
    let mut config = CliConfig::load(storage.dir());
    config.connection = match name {
        Some(name) => {
            let connections = saved_connections(storage)?;
            Some(find_connection(&connections, name)?.name.clone())
        }
        None => None,
    };
    config.save(storage.dir())?;
    if printer.is_json() {
        return printer.ok(json!({ "default": config.connection }));
    }
    match &config.connection {
        Some(name) => printer.line(&format!(
            "Commands now use \"{name}\" when no connection is given."
        )),
        None => printer.line("No default connection."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_leave_the_url_before_it_is_saved() {
        assert_eq!(
            split_url_password("postgres://me:s%40cret@db:5432/app?sslmode=require").unwrap(),
            (
                String::from("postgres://me@db:5432/app?sslmode=require"),
                Some(String::from("s@cret"))
            )
        );
        assert_eq!(
            split_url_password("postgres://me:pa#ss@db/app").unwrap(),
            (
                String::from("postgres://me@db/app"),
                Some(String::from("pa#ss"))
            )
        );
        assert_eq!(
            split_url_password("mysql://me@db/app").unwrap(),
            (String::from("mysql://me@db/app"), None)
        );
        assert!(split_url_password("clickhouse://db/app?password=x").is_err());
    }

    #[test]
    fn driver_names_accept_common_spellings() {
        assert_eq!(driver("PostgreSQL").unwrap(), DriverKind::Postgres);
        assert_eq!(driver("mongo").unwrap(), DriverKind::MongoDb);
        assert!(driver("nope").is_err());
    }
}
