use domain::DriverKind;
use gpui::svg;
use ui::prelude::*;

use crate::connect_screen::ConnectScreen;

const TILE_HEIGHT: Pixels = px(62.);

impl ConnectScreen {
    fn render_driver_tile(&self, driver: DriverKind, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let selected = self.form.driver == driver;
        let brand = domain_ui::driver_color(driver);
        v_flex()
            .id(("connect-driver", driver as usize))
            .h(TILE_HEIGHT)
            .min_w_0()
            .items_center()
            .justify_center()
            .gap_1p5()
            .px_1()
            .rounded_lg()
            .border_1()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    this.bg(colors.accent.opacity(0.08))
                        .border_color(colors.accent)
                } else {
                    this.bg(colors.element.opacity(0.5))
                        .border_color(colors.border_variant)
                        .hover(|style| style.bg(colors.element_hover).border_color(colors.border))
                }
            })
            .child(
                svg()
                    .path(domain_ui::driver_icon(driver).path())
                    .size(rems_from_px(22.))
                    .flex_none()
                    .text_color(brand),
            )
            .child(
                h_flex().max_w_full().justify_center().child(
                    Label::new(match driver {
                        DriverKind::CockroachDb => t("Cockroach"),
                        DriverKind::SqlServer => t("SQL Server"),
                        other => other.name(),
                    })
                    .size(LabelSize::XSmall)
                    .weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .color(if selected {
                        Color::Default
                    } else {
                        Color::Muted
                    })
                    .truncate(),
                ),
            )
            .tooltip(ui::Tooltip::text(format!(
                "{} · {} · {}",
                driver.name(),
                t(driver.family().label()),
                driver.info().language.label()
            )))
            .on_click(cx.listener(move |this, _, window, cx| this.set_driver(driver, window, cx)))
            .into_any_element()
    }

    fn render_driver_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let tiles: Vec<AnyElement> = DriverKind::ALL
            .into_iter()
            .filter(|driver| session::db::is_supported(*driver))
            .map(|driver| self.render_driver_tile(driver, cx))
            .collect();
        div()
            .grid()
            .grid_cols(if self.card_width < px(500.) { 4 } else { 6 })
            .gap_2()
            .children(tiles)
            .into_any_element()
    }

    pub(crate) fn render_driver(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.selected.is_none() || self.picker_open).then(|| self.render_driver_grid(cx))
    }
}
