use actions::workspace::OpenSql;
use gpui::Action;
use syntax::CodeBlock;
use ui::prelude::*;

use crate::{
    item::TableStructureItem,
    util::{copier, copy_to_clipboard},
};

impl TableStructureItem {
    pub(crate) fn render_ddl(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let ddl = SharedString::from(self.structure.ddl.to_string());
        let connection = self.connection;
        let title = SharedString::from(format!("{}.ddl.sql", self.table));
        let open = OpenSql {
            connection: Some(connection),
            title,
            sql: ddl.clone(),
        };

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
                        Label::new(format!("CREATE statement · {} lines", self.ddl.len()))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("ddl-open", "Open in editor")
                            .icon(IconName::FilePlus)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let open = open.clone();
                                move |_, window, cx| window.dispatch_action(open.boxed_clone(), cx)
                            }),
                    )
                    .child(
                        Button::new("ddl-copy", "Copy")
                            .icon(IconName::Copy)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let ddl = ddl.clone();
                                move |_, _, cx| copy_to_clipboard(cx, &ddl, "DDL")
                            }),
                    ),
            )
            .child(
                div()
                    .id("ddl-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .context_menu(move |menu, _, _| {
                        menu.header("DDL")
                            .entry("Copy DDL", Some(IconName::Copy), copier(ddl.clone(), "DDL"))
                            .action(
                                "Open in editor",
                                Some(IconName::FilePlus),
                                open.boxed_clone(),
                            )
                    })
                    .child(CodeBlock::new("structure-ddl", self.ddl.clone()).line_numbers(true)),
            )
    }
}
