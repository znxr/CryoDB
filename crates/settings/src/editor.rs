use gpui::SharedString;

#[derive(Clone, PartialEq, Debug)]
pub struct EditorSettings {
    pub font_family: SharedString,
    pub tab_size: u8,
    pub line_numbers: bool,
    pub highlight_active_line: bool,
    pub word_wrap: bool,
    pub format_on_run: bool,
    pub autocomplete: bool,
    pub ai_completions: bool,
    pub cli_completions: bool,
    pub uppercase_keywords: bool,
    pub vim_mode: bool,
    pub query_parameters: bool,
    pub notify_long_queries: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            font_family: SharedString::new_static(theme::DEFAULT_MONO_FONT),
            tab_size: 4,
            line_numbers: true,
            highlight_active_line: true,
            word_wrap: false,
            format_on_run: false,
            autocomplete: true,
            ai_completions: false,
            cli_completions: false,
            uppercase_keywords: true,
            vim_mode: false,
            query_parameters: true,
            notify_long_queries: true,
        }
    }
}
