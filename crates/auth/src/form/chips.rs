use domain::Environment;
use ui::{Chip, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    model::{AuthMethod, Field, FormState, Method, Section},
};

const TIMEOUTS: [(Field, &str, &str); 3] = [
    (Field::ConnectTimeout, "10", "Connect timeout"),
    (Field::QueryTimeout, "60", "Query timeout"),
    (Field::Keepalive, "30", "Keepalive"),
];

pub(crate) struct Summary {
    pub section: Section,
    pub label: SharedString,
    pub color: Color,
}

impl Summary {
    fn new(section: Section, label: impl Into<SharedString>) -> Self {
        Self {
            section,
            label: label.into(),
            color: Color::Muted,
        }
    }

    fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
}

impl ConnectScreen {
    fn connection_chips(&self, out: &mut Vec<Summary>) {
        let form = &self.form;
        if self.is_file() {
            if form.create_if_missing {
                out.push(Summary::new(Section::Connection, "Create if missing"));
            }
            if form.open_read_only {
                out.push(Summary::new(Section::Connection, "File read-only"));
            }
        } else if form.method != Method::HostPort {
            out.push(Summary::new(Section::Connection, form.method.label()));
        }
    }

    fn auth_chips(&self, defaults: &FormState, out: &mut Vec<Summary>) {
        let form = &self.form;
        if self.is_file() {
            return;
        }
        if form.auth != defaults.auth {
            let color = if form.auth == AuthMethod::NoAuth {
                Color::Warning
            } else {
                Color::Muted
            };
            out.push(Summary::new(Section::Authentication, form.auth.short()).color(color));
        } else if form.auth.uses_secret() && (form.ask_every_time || !form.save_password) {
            out.push(Summary::new(Section::Authentication, "Ask for password"));
        }
    }

    fn transport_chips(&self, cx: &App, out: &mut Vec<Summary>) {
        let form = &self.form;
        if self.is_file() {
            return;
        }
        if form.ssl {
            let modes = drivers::ssl_modes(form.driver);
            let mode = modes.get(form.ssl_mode).copied().unwrap_or(modes[0]);
            out.push(Summary::new(Section::Security, format!("SSL {mode}")).color(Color::Success));
        } else if matches!(
            form.environment,
            Environment::Production | Environment::Staging
        ) {
            out.push(Summary::new(Section::Security, "SSL off").color(Color::Warning));
        }
        if form.ssh {
            let host = self.text(Field::SshHost, cx);
            let label = if host.is_empty() {
                "SSH tunnel".to_string()
            } else {
                format!("SSH via {host}")
            };
            out.push(Summary::new(Section::Ssh, label).color(Color::Info));
        }
    }

    fn option_chips(&self, defaults: &FormState, cx: &App, out: &mut Vec<Summary>) {
        let form = &self.form;
        if form.auto_commit != defaults.auto_commit {
            out.push(Summary::new(Section::Options, "Manual commit"));
        }
        if form.confirm_destructive != defaults.confirm_destructive {
            out.push(Summary::new(
                Section::Options,
                if form.confirm_destructive {
                    "Confirm writes"
                } else {
                    "No write confirmation"
                },
            ));
        }
        if form.row_limit != defaults.row_limit {
            out.push(Summary::new(
                Section::Options,
                format!("Row limit {}", form.row_limit),
            ));
        }
        if form.timezone != defaults.timezone {
            out.push(Summary::new(Section::Options, form.timezone.clone()));
        }
        if drivers::has_charset(form.driver) && form.charset != defaults.charset {
            out.push(Summary::new(Section::Options, form.charset.clone()));
        }
        for (field, default, label) in TIMEOUTS {
            let value = self.text(field, cx);
            if !value.is_empty() && value != default {
                out.push(Summary::new(Section::Options, format!("{label} {value}s")));
            }
        }
        if !self.text(Field::StartupSql, cx).trim().is_empty() {
            out.push(Summary::new(Section::Options, "Startup script"));
        }
    }

    fn parameter_chips(&self, cx: &App, out: &mut Vec<Summary>) {
        let pairs = self.param_pairs(cx);
        let defaults = drivers::default_params(self.form.driver);
        let unchanged = pairs.len() == defaults.len()
            && pairs
                .iter()
                .zip(defaults)
                .all(|((key, value), (default_key, default_value))| {
                    key == default_key && value == default_value
                });
        if unchanged {
            return;
        }
        let label = match pairs.len() {
            0 => "No parameters".to_string(),
            1 => "1 parameter".to_string(),
            count => format!("{count} parameters"),
        };
        out.push(Summary::new(Section::Advanced, label));
    }

    fn general_chips(&self, out: &mut Vec<Summary>) {
        let form = &self.form;
        if form.group.as_ref() != drivers::default_group(form.environment) {
            out.push(Summary::new(Section::General, form.group.clone()));
        }
        if let Some(color) = form.color.color() {
            out.push(
                Summary::new(Section::General, format!("{} tag", form.color.label())).color(color),
            );
        }
    }

    pub(crate) fn advanced_summaries(&self, cx: &App) -> Vec<Summary> {
        let defaults = FormState::new(self.form.driver, self.form.environment);
        let mut out = Vec::new();
        self.connection_chips(&mut out);
        self.auth_chips(&defaults, &mut out);
        self.transport_chips(cx, &mut out);
        self.option_chips(&defaults, cx, &mut out);
        self.parameter_chips(cx, &mut out);
        self.general_chips(&mut out);
        out
    }

    pub(crate) fn render_advanced_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let summaries = self.advanced_summaries(cx);
        if summaries.is_empty() {
            return None;
        }
        let chips: Vec<AnyElement> = summaries
            .into_iter()
            .enumerate()
            .map(|(ix, summary)| {
                let section = summary.section;
                Chip::new(("connect-advanced-chip", ix), summary.label)
                    .icon(section.icon())
                    .color(summary.color)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_advanced(Some(section), cx)),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            h_flex()
                .flex_wrap()
                .gap_1p5()
                .children(chips)
                .into_any_element(),
        )
    }
}
