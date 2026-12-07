#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConnectionSettings {
    pub connect_timeout_secs: u32,
    pub keepalive_secs: u32,
    pub read_only_by_default: bool,
    pub confirm_destructive: bool,
    pub use_ssh_agent: bool,
    pub reconnect_automatically: bool,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 10,
            keepalive_secs: 30,
            read_only_by_default: false,
            confirm_destructive: true,
            use_ssh_agent: true,
            reconnect_automatically: true,
        }
    }
}
