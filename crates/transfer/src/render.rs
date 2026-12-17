use gpui::Focusable;
use ui::{Checkbox, EmptyState, SegmentedControl, Spinner, Switch, prelude::*};

use crate::item::{Mode, Phase, TableStatus, TransferItem};

fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

const PREVIEW_ROWS: usize = 50;
const PREVIEW_COLUMNS: usize = 40;
const PREVIEW_CHARS: usize = 60;

fn preview_text(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(PREVIEW_CHARS) {
        Some((index, _)) => format!("{}…", &line[..index]),
        None if line.len() < text.len() => format!("{line}…"),
        None => line.to_string(),
    }
}

fn field_label(label: &'static str) -> impl IntoElement {
    div()
        .w(rems_from_px(120.))
        .flex_none()
        .child(Label::new(label).size(LabelSize::Small).color(Color::Muted))
}

impl TransferItem {
    fn connection_select(
        &self,
        id: &'static str,
        current: Option<domain::ConnectionId>,
        source: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let label = Self::connection_label(current, cx)
            .unwrap_or_else(|| SharedString::from(t("Choose connection")));
        let options = Self::sql_connections(cx)
            .into_iter()
            .map(|(conn, name, driver)| {
                let weak = weak.clone();
                SelectOption::new(name)
                    .detail(driver.info().name)
                    .selected(current == Some(conn))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| {
                            if source {
                                this.set_source(conn, cx)
                            } else {
                                this.set_target(conn, cx)
                            }
                        })
                        .ok();
                    })
            });
        Select::new(id, label)
            .icon(IconName::Database)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .placeholder(current.is_none())
            .disabled(self.is_running())
            .options(options)
    }

    fn option_switch(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        toggle: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        Switch::new(id, on)
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.is_running() {
                    toggle(this);
                    cx.notify();
                }
            }))
    }

    fn render_options(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let row = |label: &'static str, content: AnyElement| {
            h_flex()
                .w_full()
                .min_h(rems_from_px(32.))
                .gap_2()
                .child(field_label(label))
                .child(content)
                .into_any_element()
        };
        if !matches!(self.mode, Mode::Import | Mode::Load) {
            rows.push(row(
                t("Source"),
                self.connection_select("transfer-source", self.source, true, cx)
                    .into_any_element(),
            ));
        }
        if self.mode != Mode::Export {
            let target = self.connection_select("transfer-target", self.target, false, cx);
            let production = Self::is_production(self.target, cx);
            rows.push(row(
                t("Target"),
                h_flex()
                    .gap_2()
                    .child(target)
                    .when(production, |this| {
                        this.child(
                            Label::new(t("Production · writes go to a production database"))
                                .size(LabelSize::XSmall)
                                .color(Color::Danger),
                        )
                    })
                    .into_any_element(),
            ));
        }
        match self.mode {
            Mode::Copy => {
                rows.push(row(
                    t("Target schema"),
                    div()
                        .w(rems_from_px(220.))
                        .child(self.target_schema.clone())
                        .into_any_element(),
                ));
                rows.push(row(
                    t("Options"),
                    h_flex()
                        .gap_4()
                        .flex_wrap()
                        .child(self.option_switch(
                            "transfer-create",
                            t("Create missing tables"),
                            self.create_tables,
                            |this| this.create_tables = !this.create_tables,
                            cx,
                        ))
                        .child(self.option_switch(
                            "transfer-empty",
                            t("Empty target tables first"),
                            self.empty_first,
                            |this| this.empty_first = !this.empty_first,
                            cx,
                        ))
                        .into_any_element(),
                ));
            }
            Mode::Export => rows.push(row(
                t("Include"),
                h_flex()
                    .gap_4()
                    .child(self.option_switch(
                        "transfer-schema",
                        "CREATE TABLE statements",
                        self.include_schema,
                        |this| this.include_schema = !this.include_schema,
                        cx,
                    ))
                    .child(self.option_switch(
                        "transfer-rows",
                        t("Rows as INSERT statements"),
                        self.include_rows,
                        |this| this.include_rows = !this.include_rows,
                        cx,
                    ))
                    .into_any_element(),
            )),
            Mode::Import => {
                let file = self
                    .import_file
                    .as_ref()
                    .map(|path| path.display().to_string());
                rows.push(row(
                    t("File"),
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(
                            Button::new("transfer-file", t("Choose file…"))
                                .icon(IconName::FolderOpen)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Outlined)
                                .disabled(self.is_running())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick_import_file(window, cx)
                                })),
                        )
                        .child(
                            Label::new(file.unwrap_or_else(|| String::from(t("No file chosen"))))
                                .size(LabelSize::Small)
                                .mono()
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .into_any_element(),
                ));
                rows.push(row(
                    t("Options"),
                    self.option_switch(
                        "transfer-continue",
                        t("Keep going after a failed statement"),
                        self.continue_on_error,
                        |this| this.continue_on_error = !this.continue_on_error,
                        cx,
                    )
                    .into_any_element(),
                ));
            }
            Mode::Load => {
                let file = self
                    .load_file
                    .as_ref()
                    .map(|path| path.display().to_string());
                rows.push(row(
                    t("File"),
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(
                            Button::new("transfer-load-file", t("Choose file…"))
                                .icon(IconName::FolderOpen)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Outlined)
                                .disabled(self.is_running())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick_load_file(window, cx)
                                })),
                        )
                        .child(
                            Label::new(file.unwrap_or_else(|| String::from(t("No file chosen"))))
                                .size(LabelSize::Small)
                                .mono()
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .into_any_element(),
                ));
                rows.push(row(
                    t("Table"),
                    div()
                        .w(rems_from_px(260.))
                        .child(self.load_table.clone())
                        .into_any_element(),
                ));
                rows.push(row(
                    t("Options"),
                    h_flex()
                        .gap_4()
                        .flex_wrap()
                        .child(self.option_switch(
                            "transfer-load-create",
                            t("Create the table if it's missing"),
                            self.create_tables,
                            |this| this.create_tables = !this.create_tables,
                            cx,
                        ))
                        .child(self.option_switch(
                            "transfer-load-empty",
                            t("Empty the table first"),
                            self.empty_first,
                            |this| this.empty_first = !this.empty_first,
                            cx,
                        ))
                        .into_any_element(),
                ));
            }
        }
        v_flex().w_full().gap_1().children(rows)
    }

    fn render_tables(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        if self.source.is_none() {
            return div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::Database,
                    t("Choose a source connection"),
                    t("Its tables appear here. Pick the ones to move."),
                ))
                .into_any_element();
        }
        if self.tables.is_empty() {
            return div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::Table,
                    t("No tables yet"),
                    t("Cryo is loading the catalog, or this database has no tables."),
                ))
                .into_any_element();
        }
        let selected = self.selected_count();
        let total = self.tables.len();
        let running = self.is_running();
        let header = h_flex()
            .w_full()
            .flex_none()
            .px_4()
            .h(rems_from_px(34.))
            .gap_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                Label::new(tf("Tables · {} of {} selected", &[&selected, &total]))
                    .size(LabelSize::Small)
                    .medium(),
            )
            .child(div().flex_1())
            .child(
                Button::new("transfer-all", t("Select all"))
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .disabled(running)
                    .on_click(cx.listener(|this, _, _, cx| this.select_all(true, cx))),
            )
            .child(
                Button::new("transfer-none", t("Select none"))
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .disabled(running)
                    .on_click(cx.listener(|this, _, _, cx| this.select_all(false, cx))),
            );
        let rows = self.tables.iter().enumerate().map(|(ix, row)| {
            let (status, color) = match &row.status {
                TableStatus::Idle => (String::new(), Color::Muted),
                TableStatus::Waiting => (String::from(t("Waiting")), Color::Muted),
                TableStatus::Running { done, total } => (
                    match total {
                        Some(total) => {
                            format!("{} / {}", thousands(*done as u64), thousands(*total))
                        }
                        None => thousands(*done as u64),
                    },
                    Color::Accent,
                ),
                TableStatus::Done { rows } => {
                    (tf("{} rows", &[&thousands(*rows as u64)]), Color::Success)
                }
                TableStatus::Failed(error) => (error.to_string(), Color::Danger),
            };
            let progress = match &row.status {
                TableStatus::Running {
                    done,
                    total: Some(total),
                } if *total > 0 => Some((*done as f32 / *total as f32).clamp(0., 1.)),
                TableStatus::Done { .. } => Some(1.),
                _ => None,
            };
            h_flex()
                .id(("transfer-table", ix))
                .w_full()
                .h(rems_from_px(30.))
                .px_4()
                .gap_2()
                .border_b_1()
                .border_color(colors.border_variant.opacity(0.4))
                .when(!running, |this| {
                    this.cursor_pointer()
                        .hover(|this| this.bg(colors.element_hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_table(ix, cx)))
                })
                .child(
                    Checkbox::new(("transfer-check", ix), row.selected).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if !this.is_running() {
                                this.toggle_table(ix, cx)
                            }
                        },
                    )),
                )
                .child(
                    Icon::new(IconName::Table)
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    Label::new(row.label())
                        .size(LabelSize::Small)
                        .mono()
                        .truncate(),
                )
                .child(div().flex_1())
                .when_some(progress, |this, progress| {
                    this.child(
                        div()
                            .w(rems_from_px(120.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(colors.element)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(relative(progress))
                                    .bg(colors.accent),
                            ),
                    )
                })
                .child(
                    div().max_w(rems_from_px(420.)).child(
                        Label::new(status)
                            .size(LabelSize::XSmall)
                            .color(color)
                            .truncate(),
                    ),
                )
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                v_flex()
                    .id("transfer-tables")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_import(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let Some((done, total, failed)) = self.import_progress else {
            return div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::FileCode,
                    t("Run a .sql file"),
                    t("Cryo splits the file into statements and runs them in order on the target, in groups, with progress you can cancel."),
                ))
                .into_any_element();
        };
        let fraction = if total == 0 {
            1.
        } else {
            done as f32 / total as f32
        };
        v_flex()
            .flex_1()
            .p_6()
            .gap_2()
            .child(
                Label::new(format!(
                    "{}{}",
                    ui::tf(
                        "{} of {} statements",
                        &[&thousands(done as u64), &thousands(total as u64)],
                    ),
                    if failed > 0 {
                        ui::tf(" · {} failed", &[&failed])
                    } else {
                        String::new()
                    }
                ))
                .size(LabelSize::Small),
            )
            .child(
                div()
                    .w_full()
                    .h(px(6.))
                    .rounded_full()
                    .bg(colors.element)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .w(relative(fraction.clamp(0., 1.)))
                            .bg(colors.accent),
                    ),
            )
            .into_any_element()
    }

    fn render_load(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let Some(data) = self.load_data.clone() else {
            let (title, body) = if self.load_reading {
                (t("Reading the file…"), t("Large files take a moment."))
            } else {
                (
                    t("Import a CSV, JSON or Excel file"),
                    t(
                        "Choose a file to preview it. Cryo matches its columns to the table by name, or creates the table with types read from the data.",
                    ),
                )
            };
            return div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(IconName::Upload, title, body))
                .into_any_element();
        };
        let driver = self
            .target
            .and_then(|id| {
                Self::sql_connections(cx)
                    .into_iter()
                    .find(|(known, _, _)| *known == id)
            })
            .map_or(domain::DriverKind::Postgres, |(_, _, driver)| driver);
        let shown = data.columns.len().min(PREVIEW_COLUMNS);
        let types: Vec<String> = session::import::infer_columns(&data, driver)
            .into_iter()
            .take(shown)
            .map(|column| format!("{:?}", column.ty).to_lowercase())
            .collect();
        let mut summary = tf(
            "{} rows · {} columns",
            &[&thousands(data.rows.len() as u64), &data.columns.len()],
        );
        if data.truncated {
            summary.push_str(" · ");
            summary.push_str(t(
                "the file is larger than the import limit, only part of it was read",
            ));
        }
        let cell = |text: String, color: Color| {
            div().w(rems_from_px(150.)).flex_none().px_2().child(
                Label::new(text)
                    .size(LabelSize::XSmall)
                    .mono()
                    .color(color)
                    .truncate(),
            )
        };
        let header = h_flex()
            .h(rems_from_px(40.))
            .flex_none()
            .border_b_1()
            .border_color(colors.border_variant)
            .children(
                data.columns
                    .iter()
                    .take(shown)
                    .zip(&types)
                    .map(|(name, ty)| {
                        v_flex()
                            .w(rems_from_px(150.))
                            .flex_none()
                            .px_2()
                            .child(
                                Label::new(name.clone())
                                    .size(LabelSize::Small)
                                    .medium()
                                    .truncate(),
                            )
                            .child(
                                Label::new(ty.clone())
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                    }),
            );
        let rows = data.rows.iter().take(PREVIEW_ROWS).map(|row| {
            h_flex()
                .h(rems_from_px(24.))
                .flex_none()
                .border_b_1()
                .border_color(colors.border_variant.opacity(0.4))
                .children(row.iter().take(shown).map(|value| match value {
                    Some(text) => cell(preview_text(text), Color::Default),
                    None => cell(String::from("NULL"), Color::Muted),
                }))
        });
        let progress = self.load_progress.map(|(done, total)| {
            let fraction = if total == 0 {
                1.
            } else {
                done as f32 / total as f32
            };
            div()
                .w(rems_from_px(160.))
                .h(px(4.))
                .rounded_full()
                .bg(colors.element)
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(fraction.clamp(0., 1.)))
                        .bg(colors.accent),
                )
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .px_4()
                    .h(rems_from_px(34.))
                    .gap_3()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        Label::new(summary)
                            .size(LabelSize::Small)
                            .medium()
                            .truncate(),
                    )
                    .child(div().flex_1())
                    .children(progress),
            )
            .child(
                div()
                    .id("transfer-load-preview")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .child(v_flex().px_2().child(header).children(rows)),
            )
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let running = self.is_running();
        let (message, color) = match &self.phase {
            Phase::Idle => (None, Color::Muted),
            Phase::Running(label) => (Some(label.clone()), Color::Muted),
            Phase::Done(label) => (Some(label.clone()), Color::Success),
            Phase::Failed(label) => (Some(label.clone()), Color::Danger),
        };
        let action = match self.mode {
            Mode::Copy => t("Copy tables"),
            Mode::Export => t("Export…"),
            Mode::Import => t("Run file"),
            Mode::Load => t("Import rows"),
        };
        h_flex()
            .w_full()
            .flex_none()
            .h(rems_from_px(44.))
            .px_4()
            .gap_2()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(ui::chrome_background(cx))
            .when(running, |this| {
                this.child(Spinner::new().id("transfer-spinner").size(IconSize::Small))
            })
            .child(div().flex_1().min_w_0().children(message.map(|message| {
                Label::new(message)
                    .size(LabelSize::Small)
                    .color(color)
                    .truncate()
            })))
            .child(if running {
                Button::new("transfer-cancel", t("Cancel"))
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    .into_any_element()
            } else {
                Button::new("transfer-start", action)
                    .icon(match self.mode {
                        Mode::Copy => IconName::ArrowLeftRight,
                        Mode::Export => IconName::Download,
                        Mode::Import => IconName::Play,
                        Mode::Load => IconName::Upload,
                    })
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Filled)
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
                    .into_any_element()
            })
    }
}

impl Render for TransferItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let selected = Mode::ALL
            .iter()
            .position(|mode| *mode == self.mode)
            .unwrap_or(0);
        let modes = Mode::ALL
            .iter()
            .fold(
                SegmentedControl::new("transfer-modes")
                    .size(ButtonSize::Compact)
                    .selected(selected),
                |control, mode| control.option(mode.label(), None),
            )
            .on_select(move |index, _, cx| {
                if let Some(mode) = Mode::ALL.get(index).copied() {
                    weak.update(cx, |this, cx| this.set_mode(mode, cx)).ok();
                }
            });
        let options = self.render_options(cx);
        let body = match self.mode {
            Mode::Import => self.render_import(cx),
            Mode::Load => self.render_load(cx),
            _ => self.render_tables(cx),
        };
        let footer = self.render_footer(cx);
        v_flex()
            .id("transfer")
            .key_context("Transfer")
            .track_focus(&self.focus_handle(cx))
            .size_full()
            .bg(colors.background)
            .child(
                v_flex()
                    .w_full()
                    .flex_none()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(h_flex().child(modes))
                    .child(options),
            )
            .child(body)
            .child(footer)
    }
}
