use std::time::Duration;

use domain::{Connection, Environment};

pub const SIMULATED_LATENCY: Duration = Duration::from_millis(800);

pub const ENVIRONMENTS: [Environment; 4] = Environment::ALL;

pub const fn environment_name(environment: Environment) -> &'static str {
    environment.name()
}

pub fn connection_url(connection: &Connection) -> String {
    let profile = &connection.profile;
    if !profile.url.trim().is_empty() {
        return profile.url.trim().to_string();
    }
    let scheme = connection.driver.info().scheme;
    if profile.is_file_based() {
        return format!("{scheme}://{}", connection.endpoint);
    }
    let user = connection
        .user
        .as_deref()
        .map(|user| format!("{user}@"))
        .unwrap_or_default();
    let database = profile
        .database_name()
        .map(|database| format!("/{database}"))
        .unwrap_or_default();
    format!("{scheme}://{user}{}{database}", connection.endpoint)
}
