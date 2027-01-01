//! The About page: the version, the license and a link to the project on GitHub.

use gpui::{IntoElement, ParentElement, Styled, div, px};
use gpui_component::button::Button;

use crate::ui::{self, GRAY, LIGHT_GRAY, WHITE, heading, text};

const PROJECT_URL: &str = env!("CARGO_PKG_REPOSITORY");

pub fn render() -> impl IntoElement {
    ui::section(
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(heading("checking", 24.0, WHITE))
            .child(text(
                concat!("Version ", env!("CARGO_PKG_VERSION")),
                14.0,
                GRAY,
            ))
            .child(text(
                "An iRacing telemetry app and overlay, with tools for the Dallara IR18 on ovals.",
                14.0,
                LIGHT_GRAY,
            ))
            .child(text(
                "Get new versions, read the instructions and report problems on GitHub:",
                14.0,
                LIGHT_GRAY,
            ))
            .child(text(PROJECT_URL, 14.0, WHITE))
            .child(
                Button::new("open-project")
                    .label("Open GitHub page")
                    .on_click(|_, _, cx| cx.open_url(PROJECT_URL)),
            )
            .child(text(
                concat!("License: ", env!("CARGO_PKG_LICENSE")),
                14.0,
                GRAY,
            )),
    )
}
