use gpui::SharedString;

#[derive(Clone, PartialEq, Debug)]
pub struct ResultsSettings {
    pub page_size: u32,
    pub null_display: SharedString,
    pub date_format: SharedString,
    pub row_numbers: bool,
    pub zebra_rows: bool,
    pub confirm_destructive: bool,
    pub max_cell_chars: u32,
}

impl Default for ResultsSettings {
    fn default() -> Self {
        Self {
            page_size: 500,
            null_display: SharedString::new_static("NULL"),
            date_format: SharedString::new_static("YYYY-MM-DD HH:mm:ss"),
            row_numbers: true,
            zebra_rows: true,
            confirm_destructive: true,
            max_cell_chars: 256,
        }
    }
}
