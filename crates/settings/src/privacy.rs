#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PrivacySettings {
    pub telemetry: bool,
    pub crash_reports: bool,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            telemetry: false,
            crash_reports: true,
        }
    }
}
