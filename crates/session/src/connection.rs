use std::time::Duration;

use domain::{Connection, Environment};

pub const SIMULATED_LATENCY: Duration = Duration::from_millis(800);

pub const ENVIRONMENTS: [Environment; 4] = [
    Environment::Production,
    Environment::Staging,
    Environment::Development,
    Environment::Local,
];

pub const fn environment_name(environment: Environment) -> &'static str {
    match environment {
        Environment::Production => "Production",
        Environment::Staging => "Staging",
        Environment::Development => "Development",
        Environment::Local => "Local",
    }
}

pub fn connection_url(connection: &Connection) -> String {
    let user = connection
        .user
        .as_deref()
        .map(|user| format!("{user}@"))
        .unwrap_or_default();
    format!(
        "{}://{user}{}",
        connection.driver.info().scheme,
        connection.endpoint
    )
}
