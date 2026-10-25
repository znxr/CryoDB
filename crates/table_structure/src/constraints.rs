use domain::{ConstraintKind, NotificationLevel};
use ui::{ContextMenuItem, EmptyState, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, header_cell, header_row, notice, row_base},
};

const KIND: Pixels = px(90.);
const NAME: Pixels = px(240.);

fn kind_color(kind: ConstraintKind) -> Color {
    match kind {
        ConstraintKind::Check => Color::Info,
        ConstraintKind::Unique => Color::Accent,
        ConstraintKind::Exclusion => Color::Warning,
        ConstraintKind::NotNull => Color::Muted,
    }
}

impl TableStructureItem {
    pub(crate) fn render_constraints(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.constraints.is_empty() {
            return EmptyState::new(
                IconName::Shield,
                "No constraints",
                "Only keys and column defaults guard this table.",
            )
            .into_any_element();
        }
        let syntax = cx.theme().syntax;
        let qualified = SharedString::from(self.qualified_name());

        let header = header_row(cx)
            .child(header_cell("KIND", Some(KIND)))
            .child(header_cell("NAME", Some(NAME)))
            .child(header_cell("DEFINITION", None));

        let rows = structure.constraints.iter().enumerate().map(|(ix, constraint)| {
            let name = SharedString::from(constraint.name.to_string());
            let definition = SharedString::from(constraint.definition.to_string());
            let highlighted = syntax::highlight_line(&constraint.definition);
            let menu = {
                let name = name.clone();
                let definition = definition.clone();
                let qualified = qualified.clone();
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    menu.header(name.clone())
                        .entry("Copy name", Some(IconName::Copy), copier(name.clone(), "Constraint name"))
                        .entry(
                            "Copy definition",
                            Some(IconName::Code),
                            copier(definition.clone(), "Constraint"),
                        )
                        .entry(
                            "Validate constraint",
                            Some(IconName::CheckCircle),
                            notice(
                                NotificationLevel::Success,
                                "Constraint validated",
                                format!("ALTER TABLE {qualified} VALIDATE CONSTRAINT {name}; all rows pass."),
                            ),
                        )
                        .separator()
                        .item(
                            ContextMenuItem::new("Drop constraint…")
                                .icon(IconName::Trash)
                                .danger()
                                .on_click(notice(
                                    NotificationLevel::Error,
                                    "Drop blocked",
                                    format!("Dropping {name} is disabled in this preview."),
                                )),
                        )
                }
            };
            row_base(("constraint-row", ix), false, cx)
                .context_menu(menu)
                .child(
                    cell(Some(KIND))
                        .child(Tag::new(constraint.kind.label()).color(kind_color(constraint.kind))),
                )
                .child(
                    cell(Some(NAME))
                        .child(Label::new(name.clone()).size(LabelSize::Small).mono().truncate()),
                )
                .child(
                    cell(None).child(
                        div()
                            .font_mono(cx)
                            .text_size(px(12.))
                            .text_color(syntax.identifier)
                            .min_w_0()
                            .ellipsis()
                            .child(syntax::styled_line(&highlighted, &syntax)),
                    ),
                )
        });

        v_flex()
            .size_full()
            .child(header)
            .child(
                v_flex()
                    .id("structure-constraints")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }
}
