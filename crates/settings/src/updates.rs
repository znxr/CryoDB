#[derive(Clone, PartialEq, Eq, Debug)]
pub struct UpdateSettings {
    pub check_on_start: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check_on_start: true,
        }
    }
}
