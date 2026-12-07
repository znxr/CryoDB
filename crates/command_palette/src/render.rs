use std::ops::Range;

use gpui::{HighlightStyle, MouseMoveEvent, StyledText, uniform_list};
use ui::{DriverMarkSize, EmptyState, Kbd, prelude::*};

use crate::{
    entry::{EntryKind, Leading, PaletteEntry, Section},
    menu,
    mode::Mode,
    palette::{CommandPalette, Row},
    recent,
};

const MAX_VISIBLE_ROWS: usize = 11;
const LIST_PADDING: Rems = rems_from_px(4.);

fn row_height(cx: &App) -> Rems {
    ui::density_rems(32., 28., cx)
}

impl CommandPalette {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let mode = self.mode;
        let chip = (mode != Mode::All).then(|| {
            h_flex()
                .id("palette-mode-chip")
                .flex_none()
                .h(rems_from_px(22.))
                .pl_2()
                .pr_1()
                .gap_1()
                .rounded_md()
                .bg(colors.accent_muted)
                .cursor_pointer()
                .child(
                    Icon::new(mode.icon())
                        .size(IconSize::XSmall)
                        .color(Color::Accent),
                )
                .child(
                    Label::new(mode.label())
                        .size(LabelSize::XSmall)
                        .color(Color::Accent),
                )
                .child(
                    Icon::new(IconName::Close)
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
                .tooltip(Tooltip::text(t("Search everything")))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.set_mode(Mode::All, window, cx)
                }))
        });

        h_flex()
            .flex_none()
            .h(rems_from_px(48.))
            .pl_2()
            .pr_3()
            .gap_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(div().flex_1().min_w_0().child(self.input.clone()))
            .children(chip)
            .into_any_element()
    }

    pub(crate) fn render_body(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.entries.is_empty() {
            return self.render_empty(cx);
        }
        let visible = self.rows.len().min(MAX_VISIBLE_ROWS);
        uniform_list(
            "command-palette-rows",
            self.rows.len(),
            cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(self.scroll.clone())
        .w_full()
        .h(row_height(cx) * visible as f32 + LIST_PADDING * 2.)
        .px_1p5()
        .py(LIST_PADDING)
        .into_any_element()
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.rows.clone();
        range
            .filter_map(|ix| rows.get(ix).copied())
            .map(|row| match row {
                Row::Header {
                    section,
                    count,
                    more,
                } => self.render_section_header(section, count, more, cx),
                Row::Entry(ix) => self.render_entry(ix, cx),
            })
            .collect()
    }

    fn render_section_header(
        &self,
        section: Section,
        count: usize,
        more: Option<Mode>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let palette = cx.entity().downgrade();
        let action = match (section, more) {
            (Section::Recent, _) => Some(
                Button::new("palette-clear-recent", t("Clear"))
                    .style(ButtonStyle::Ghost)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        recent::clear(cx);
                        this.refresh(cx);
                    })),
            ),
            (_, Some(mode)) => Some(
                Button::new(
                    SharedString::from(format!("palette-more-{}", section.title())),
                    t("Show all"),
                )
                .end_icon(IconName::ArrowRight)
                .style(ButtonStyle::Ghost)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_mode(mode, window, cx)
                })),
            ),
            _ => None,
        };
        h_flex()
            .id(SharedString::from(format!(
                "palette-section-{}",
                section.title()
            )))
            .h(row_height(cx))
            .w_full()
            .px_2()
            .pt_1()
            .gap_1p5()
            .child(
                Label::new(section.title())
                    .size(LabelSize::XSmall)
                    .semibold()
                    .color(Color::Muted),
            )
            .child(
                div().px(px(5.)).rounded(px(4.)).bg(colors.element).child(
                    Label::new(count.to_string())
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder),
                ),
            )
            .child(div().flex_1())
            .children(action)
            .context_menu(move |menu, _, _| menu::header_menu(menu, section, &palette))
            .into_any_element()
    }

    fn render_entry(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(entry) = self.entries.get(ix) else {
            return div().h(row_height(cx)).into_any_element();
        };
        let colors = cx.theme().colors;
        let selected = ix == self.selected;
        let leading = match entry.leading {
            Leading::Icon(icon, color) => div()
                .flex()
                .flex_none()
                .w(px(16.))
                .justify_center()
                .child(Icon::new(icon).size(IconSize::Small).color(color))
                .into_any_element(),
            Leading::Driver(driver) => {
                domain_ui::driver_mark(driver, DriverMarkSize::Small).into_any_element()
            }
        };
        let title = highlighted(entry, colors.text_accent);
        let hint = entry.hint.clone().map(|hint| {
            if matches!(entry.kind, EntryKind::Command) {
                Kbd::new(hint).into_any_element()
            } else {
                Label::new(hint)
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder)
                    .into_any_element()
            }
        });
        let menu_entry = entry.clone();
        let palette = cx.entity().downgrade();

        h_flex()
            .id(("palette-entry", ix))
            .h(row_height(cx))
            .w_full()
            .px_2()
            .gap_2()
            .rounded_md()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    this.bg(colors.element_selected)
                } else {
                    this.hover(|style| style.bg(colors.element_hover))
                }
            })
            .on_mouse_move(
                cx.listener(move |this, _: &MouseMoveEvent, _, cx| this.hover_entry(ix, cx)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.confirm_entry(ix, window, cx)
            }))
            .context_menu(move |menu, _, cx| menu::entry_menu(menu, &menu_entry, &palette, cx))
            .child(leading)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(relative(0.7))
                            .ellipsis()
                            .text_size(LabelSize::Default.px())
                            .text_color(colors.text)
                            .child(title),
                    )
                    .children(entry.detail.clone().map(|detail| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .text_size(LabelSize::XSmall.px())
                            .text_color(colors.text_placeholder)
                            .child(detail)
                    })),
            )
            .children(hint)
            .when(selected, |this| {
                this.child(
                    Icon::new(IconName::CornerDownLeft)
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
            })
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = if self.query.is_empty() {
            SharedString::from(ui::tf("No {}", &[&self.mode.label().to_lowercase()]))
        } else {
            SharedString::from(ui::tf("No results for “{}”", &[&self.query]))
        };
        let action = if self.mode != Mode::All {
            Button::new("palette-search-all", t("Search everything"))
                .icon(IconName::Search)
                .style(ButtonStyle::Outlined)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.set_mode(Mode::All, window, cx)
                }))
        } else {
            Button::new("palette-clear-query", t("Clear search"))
                .icon(IconName::Close)
                .style(ButtonStyle::Outlined)
                .size(ButtonSize::Compact)
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.clear_query(window, cx)),
                )
        };
        div()
            .w_full()
            .h(rems_from_px(220.))
            .child(EmptyState::new(IconName::Search, title, "").action(action))
            .into_any_element()
    }

    pub(crate) fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let legend = Mode::PREFIXED.map(|mode| {
            let active = self.mode == mode;
            h_flex()
                .id(SharedString::from(format!(
                    "palette-prefix-{}",
                    mode.short_label()
                )))
                .gap_1()
                .px_1()
                .h(rems_from_px(20.))
                .rounded(px(4.))
                .cursor_pointer()
                .when(active, |this| this.bg(colors.accent_muted))
                .hover(|style| style.bg(colors.element_hover))
                .child(Kbd::new(mode.prefix()))
                .child(
                    Label::new(t(mode.short_label()))
                        .size(LabelSize::XSmall)
                        .color(if active { Color::Accent } else { Color::Muted }),
                )
                .tooltip(Tooltip::text(mode.label()))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let next = if this.mode == mode { Mode::All } else { mode };
                    this.set_mode(next, window, cx)
                }))
        });
        h_flex()
            .w_full()
            .flex_none()
            .h(rems_from_px(34.))
            .px_3()
            .gap_3()
            .justify_between()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(colors.surface)
            .rounded_b_xl()
            .child(
                h_flex()
                    .gap_3()
                    .child(key_hint("\u{2191}\u{2193}", "navigate"))
                    .child(key_hint("Enter", "open"))
                    .child(key_hint("Esc", "close")),
            )
            .when(!self.gated, |this| {
                this.child(h_flex().gap_0p5().children(legend))
            })
            .into_any_element()
    }
}

fn key_hint(keys: &'static str, label: &'static str) -> Div {
    h_flex().gap_1().child(Kbd::new(keys)).child(
        Label::new(t(label))
            .size(LabelSize::XSmall)
            .color(Color::Placeholder),
    )
}

fn highlighted(entry: &PaletteEntry, accent: Hsla) -> StyledText {
    let text = StyledText::new(entry.title.clone());
    match entry.highlight.clone() {
        Some(range) if range.end <= entry.title.len() => text.with_highlights([(
            range,
            HighlightStyle {
                color: Some(accent),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..HighlightStyle::default()
            },
        )]),
        _ => text,
    }
}
