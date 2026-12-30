//! The Errors page: the problems of the app since it started, the newest first.

use checking_fuel::AppState;
use gpui::{Entity, IntoElement, ParentElement, Styled, div, px};
use gpui_component::button::Button;

use crate::app::AppModel;
use crate::ui::{self, Color, GRAY, WHITE, heading, num, text};

const ERROR_BACKGROUND_COLOR: Color = Color::rgb(50, 30, 30);
const WARNING_BACKGROUND_COLOR: Color = Color::rgb(50, 45, 30);

pub fn render(state: &AppState, model: &Entity<AppModel>) -> impl IntoElement {
    let model = model.clone();
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .child(heading("Errors", 24.0, WHITE))
        .child(
            Button::new("clear-errors")
                .label("Clear All")
                .on_click(move |_, _, cx| {
                    model.read(cx).state.lock().unwrap().clear_errors();
                    model.update(cx, |_, cx| cx.notify());
                }),
        );

    let page = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(text(
            "This page shows problems with the settings, the network and the telemetry data.",
            14.0,
            GRAY,
        ));

    if state.parse_errors.is_empty() {
        return page.child(
            ui::frame(Color::rgb(30, 40, 30), None, 16.0)
                .rounded(px(8.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(text("✓", 24.0, Color::rgb(100, 255, 100)))
                .child(text("No errors recorded", 16.0, Color::rgb(150, 255, 150))),
        );
    }

    let total = state.parse_errors.len();
    page.child(heading(
        format!("Total errors: {total}"),
        16.0,
        Color::rgb(255, 150, 150),
    ))
    .children(
        state
            .parse_errors
            .iter()
            .rev()
            .enumerate()
            .map(|(idx, error)| {
                let fill = if error.error_type == "Warning" {
                    WARNING_BACKGROUND_COLOR
                } else {
                    ERROR_BACKGROUND_COLOR
                };
                ui::frame(fill, Some((1.0, Color::rgb(80, 50, 50))), 12.0)
                    .rounded(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            // The list starts at the newest error, so the numbers count down.
                            .child(text(format!("#{}", total - idx), 12.0, GRAY))
                            .child(num(
                                error.timestamp.format("%H:%M:%S%.3f").to_string(),
                                12.0,
                                Color::rgb(150, 150, 200),
                            ))
                            .child(heading(
                                format!("[{}]", error.source),
                                12.0,
                                Color::rgb(255, 200, 100),
                            ))
                            .child(text(
                                format!("({})", error.error_type),
                                12.0,
                                Color::rgb(200, 150, 150),
                            )),
                    )
                    .child(text(error.message.clone(), 13.0, WHITE))
                    .children(error.raw_data_preview.as_ref().map(|preview| {
                        div().flex().child(text("Data: ", 11.0, GRAY)).child(num(
                            preview.clone(),
                            11.0,
                            Color::gray(150),
                        ))
                    }))
            }),
    )
}
