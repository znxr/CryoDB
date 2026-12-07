use ui::{Switch, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::{control, hint, row, toggle_row},
    model::{Field, FormState, TIMEOUTS},
};

type Apply = fn(&mut FormState, SharedString);

impl ConnectScreen {
    pub(crate) fn options_summary(&self, cx: &App) -> SharedString {
        let mut parts: Vec<String> = vec![if self.form.auto_commit {
            t("Auto-commit").into()
        } else {
            t("Manual commit").into()
        }];
        let timeout = self.text(Field::ConnectTimeout, cx);
        if !timeout.is_empty() {
            parts.push(ui::tf("{} s timeout", &[&timeout]));
        }
        parts.join(" · ").into()
    }

    fn render_choice(
        &self,
        id: &'static str,
        icon: IconName,
        current: SharedString,
        options: &'static [&'static str],
        apply: Apply,
        cx: &mut Context<Self>,
    ) -> Select {
        let weak = cx.entity().downgrade();
        let items = options.iter().map(|option| {
            let option = *option;
            let weak = weak.clone();
            SelectOption::new(t(option))
                .selected(current.as_ref() == option)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        apply(&mut this.form, SharedString::new_static(option));
                        cx.notify();
                    })
                    .ok();
                })
        });
        Select::new(id, i18n::translate(&current))
            .icon(icon)
            .full_width()
            .options(items)
    }

    fn render_switches(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_4()
            .child(toggle_row(
                Switch::new("connect-auto-commit", self.form.auto_commit).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.form.auto_commit = !this.form.auto_commit;
                        cx.notify();
                    },
                )),
                t("Auto-commit"),
                t("Commit each statement immediately. Turn off to manage transactions by hand."),
                cx,
            ))
            .child(toggle_row(
                Switch::new("connect-confirm", self.form.confirm_destructive).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.form.confirm_destructive = !this.form.confirm_destructive;
                        cx.notify();
                    }),
                ),
                t("Confirm destructive statements"),
                t("Ask before DROP, TRUNCATE, or UPDATE and DELETE without a WHERE clause."),
                cx,
            ))
    }

    pub(crate) fn render_options(&self, cx: &mut Context<Self>) -> AnyElement {
        let driver = self.form.driver;
        let limits = self.render_choice(
            "connect-row-limit",
            IconName::Table2,
            self.form.row_limit.clone(),
            &drivers::ROW_LIMITS,
            |form, value| form.row_limit = value,
            cx,
        );
        let timezone = self.render_choice(
            "connect-timezone",
            IconName::Globe,
            self.form.timezone.clone(),
            &drivers::TIMEZONES,
            |form, value| form.timezone = value,
            cx,
        );
        let mut selects = row()
            .child(control(t("Default row limit"), limits, cx))
            .child(control(t("Timezone"), timezone, cx));
        if drivers::has_charset(driver) {
            let charset = self.render_choice(
                "connect-charset",
                IconName::Type,
                self.form.charset.clone(),
                &drivers::CHARSETS,
                |form, value| form.charset = value,
                cx,
            );
            selects = selects.child(control(t("Charset"), charset, cx));
        }
        v_flex()
            .gap_4()
            .child(self.render_switches(cx))
            .child(
                row().children(TIMEOUTS.map(|(field, _, label)| {
                    self.field(ui::tf("{} (s)", &[&t(label)]), field, cx)
                })),
            )
            .child(selects)
            .when(drivers::has_app_name(driver), |this| {
                this.child(self.field(t("Application name"), Field::AppName, cx))
            })
            .child(
                v_flex()
                    .gap_1p5()
                    .child(self.field(drivers::startup_label(driver), Field::StartupSql, cx))
                    .child(hint(t("Runs after every connect."), cx)),
            )
            .into_any_element()
    }
}
