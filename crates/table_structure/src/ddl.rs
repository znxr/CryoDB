use syntax::CodeBlock;
use ui::prelude::*;

use crate::{
    item::TableStructureItem,
    util::{copier, draft},
};

impl TableStructureItem {
    pub(crate) fn render_ddl(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let ddl = SharedString::from(self.structure.ddl.to_string());
        let connection = self.connection;
        let title = SharedString::from(format!("{}.ddl.sql", self.table));
        let open = draft(connection, title.clone(), ddl.clone());

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        Icon::new(IconName::Code)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(format!("{} lines", self.ddl.len()))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("ddl-open", t("Open in editor"))
                            .icon(IconName::FilePlus)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let open = open.boxed_clone();
                                move |_, window, cx| window.dispatch_action(open.boxed_clone(), cx)
                            }),
                    )
                    .child(
                        Button::new("ddl-copy", t("Copy"))
                            .icon(IconName::Copy)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let copy = copier(ddl.clone());
                                move |_, window, cx| copy(window, cx)
                            }),
                    )
                    .child(
                        Button::new("ddl-save", t("Save…"))
                            .icon(IconName::Download)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let ddl = ddl.clone();
                                move |_, _, cx| {
                                    results::save_text_as(title.to_string(), ddl.to_string(), cx)
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .id("ddl-scroll")
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .context_menu(move |menu, _, _| {
                        menu.header("DDL")
                            .entry(t("Copy"), Some(IconName::Copy), copier(ddl.clone()))
                            .action(
                                t("Open in editor"),
                                Some(IconName::FilePlus),
                                open.boxed_clone(),
                            )
                    })
                    .child(
                        CodeBlock::new("structure-ddl", self.ddl.clone())
                            .line_numbers(true)
                            .fill(),
                    ),
            )
    }
}
