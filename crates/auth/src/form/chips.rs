use domain::Environment;
use ui::{Chip, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::advanced::parameter_count,
    model::{AuthMethod, Field, FormState, Method, Section, TIMEOUTS},
};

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
                out.push(Summary::new(Section::Connection, t("Create if missing")));
            }
            if form.open_read_only {
                out.push(Summary::new(Section::Connection, t("File read-only")));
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
        } else if form.auth.uses_secret() && !form.save_password {
            out.push(Summary::new(Section::Authentication, t("Ask for password")));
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
            out.push(Summary::new(Section::Security, t("SSL off")).color(Color::Warning));
        }
        if form.ssh {
            let host = self.text(Field::SshHost, cx);
            let label = if host.is_empty() {
                t("SSH tunnel").to_string()
            } else {
                ui::tf("SSH via {}", &[&host])
            };
            out.push(Summary::new(Section::Ssh, label).color(Color::Info));
        }
    }

    fn option_chips(&self, defaults: &FormState, cx: &App, out: &mut Vec<Summary>) {
        let form = &self.form;
        if form.auto_commit != defaults.auto_commit {
            out.push(Summary::new(Section::Options, t("Manual commit")));
        }
        if form.confirm_destructive != defaults.confirm_destructive {
            out.push(Summary::new(
                Section::Options,
                if form.confirm_destructive {
                    t("Confirm writes")
                } else {
                    t("No write confirmation")
                },
            ));
        }
        if form.row_limit != defaults.row_limit {
            out.push(Summary::new(
                Section::Options,
                ui::tf("Row limit {}", &[&form.row_limit]),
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
            out.push(Summary::new(Section::Options, t("Startup script")));
        }
    }

    fn parameter_chips(&self, cx: &App, out: &mut Vec<Summary>) {
        let count = self.param_pairs(cx).len();
        if count > 0 {
            out.push(Summary::new(Section::Advanced, parameter_count(count)));
        }
    }

    fn general_chips(&self, out: &mut Vec<Summary>) {
        let form = &self.form;
        if form.group.as_ref() != drivers::GROUPS[0] {
            out.push(Summary::new(Section::General, ui::translate(&form.group)));
        }
        if let Some(color) = form.color.color() {
            out.push(
                Summary::new(
                    Section::General,
                    ui::tf("{} tag", &[&t(form.color.label())]),
                )
                .color(color),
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
