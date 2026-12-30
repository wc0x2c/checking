//! The Sender page: the status of the iRacing sender that runs in this app.

use checking_fuel::{SenderState, SenderStatus};
use gpui::{Div, IntoElement, ParentElement, Styled, div, px};

use crate::ui::{self, Color, GRAY, GREEN, LIGHT_GRAY, RED, WHITE, YELLOW, heading, num, text};

const PANEL_FILL: Color = Color::rgb(40, 40, 50);
const PANEL_BORDER: Color = Color::rgb(80, 80, 100);

/// The icon, the text and the color of the status card.
pub fn status_line(state: &SenderState) -> (&'static str, String, Color) {
    match &state.status {
        SenderStatus::Disconnected if cfg!(windows) => {
            ("⭕", "Disconnected - Not running".into(), GRAY)
        }
        SenderStatus::Disconnected => ("⭕", "Not available on this system".into(), GRAY),
        SenderStatus::ConnectingToIRacing => ("🔄", "Connecting to iRacing...".into(), YELLOW),
        SenderStatus::WaitingForSession => ("⏳", "Waiting for iRacing session...".into(), YELLOW),
        SenderStatus::ConnectingToReceiver => (
            "🔄",
            format!("Connecting to receiver at {}...", state.target_address),
            YELLOW,
        ),
        SenderStatus::Streaming { hz, frames_sent } => (
            "",
            format!("Streaming at {hz} Hz ({frames_sent} frames sent)"),
            GREEN,
        ),
        SenderStatus::Error(msg) => ("", format!("Error: {msg}"), RED),
    }
}

/// The fill and the border of the status card.
fn status_colors(status: &SenderStatus) -> (Color, Color) {
    match status {
        SenderStatus::Streaming { .. } => (Color::rgb(20, 60, 30), GREEN),
        SenderStatus::Error(_) => (Color::rgb(80, 20, 20), RED),
        _ => (Color::rgb(60, 50, 20), YELLOW),
    }
}

fn panel(title: &str) -> Div {
    ui::frame(PANEL_FILL, Some((1.0, PANEL_BORDER)), 16.0)
        .rounded(px(8.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(heading(title.to_string(), 18.0, ui::HEADER_TEXT_COLOR).mb(px(4.0)))
}

fn key_value(label: &str, value: Div) -> Div {
    div()
        .flex()
        .child(
            div()
                .w(px(150.0))
                .child(text(label.to_string(), 14.0, GRAY)),
        )
        .child(value)
}

fn render_details(state: &SenderState) -> Div {
    let gray = |s: &str| text(s.to_string(), 14.0, GRAY);
    let details = panel("Status Details");
    match &state.status {
        SenderStatus::Disconnected if !cfg!(windows) => details.child(gray(
            "iRacing runs only on Windows, so this app only receives telemetry here. Start checking on the iRacing PC to send it.",
        )),
        SenderStatus::Disconnected => details.child(gray("The sender is not currently running.")).child(gray(
            "The application will automatically attempt to connect to iRacing when it's running.",
        )),
        SenderStatus::ConnectingToIRacing => details
            .child(text("Attempting to connect to iRacing shared memory...", 14.0, YELLOW))
            .child(gray("Make sure iRacing is running and you're in a session.")),
        SenderStatus::WaitingForSession => details
            .child(text("Connected to iRacing, waiting for active session...", 14.0, YELLOW))
            .child(gray("Join a session or start a test drive to begin streaming telemetry.")),
        SenderStatus::ConnectingToReceiver => details.child(text(
            format!("Connecting to receiver at {}...", state.target_address),
            14.0,
            YELLOW,
        )),
        SenderStatus::Streaming { hz, frames_sent } => details
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(text("●", 20.0, GREEN))
                    .child(text("Actively streaming telemetry data", 14.0, GREEN)),
            )
            .child(key_value("Update Rate:", num(format!("{hz} Hz"), 14.0, WHITE)))
            .child(key_value("Frames Sent:", num(frames_sent.to_string(), 14.0, WHITE)))
            .child(key_value("Target:", num(state.target_address.clone(), 14.0, WHITE))),
        SenderStatus::Error(msg) => details
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(text("✗", 20.0, RED))
                    .child(text("An error occurred:", 14.0, RED)),
            )
            .child(num(msg.clone(), 14.0, Color::rgb(255, 150, 150)))
            .child(gray("The application will automatically retry...")),
    }
}

pub fn render(state: &SenderState) -> impl IntoElement {
    let (icon, status, color) = status_line(state);
    let (fill, border) = status_colors(&state.status);
    let bullet = |s: &str| text(format!("  •  {s}"), 13.0, LIGHT_GRAY);

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(heading("iRacing Sender", 24.0, WHITE))
        .child(
            ui::frame(fill, Some((2.0, border)), 16.0)
                .rounded(px(8.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(text(icon, 28.0, color))
                .child(heading(status, 20.0, color)),
        )
        .child(panel("Configuration").child(key_value(
            "Target Address:",
            num(state.target_address.clone(), 14.0, WHITE),
        )).child(text(
            "To show the telemetry on a second PC, start checking on both PCs. On the iRacing PC, set sender_target in overlay_config.toml to the address of the second PC, for example \"192.168.1.20:5555\". Then start the app again.",
            13.0,
            LIGHT_GRAY,
        )))
        .child(render_details(state))
        .child(
            ui::frame(Color::rgb(30, 35, 45), Some((1.0, Color::rgb(60, 70, 90))), 16.0)
                .rounded(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(heading("ℹ About the Sender", 16.0, Color::rgb(150, 180, 220)))
                .child(text(
                    "The sender connects to iRacing's shared memory and streams telemetry data to this application.",
                    13.0,
                    LIGHT_GRAY,
                ))
                .child(text("It will automatically:", 13.0, LIGHT_GRAY))
                .child(bullet("Detect when iRacing is running"))
                .child(bullet("Wait for an active session"))
                .child(bullet("Stream telemetry at ~60 Hz"))
                .child(bullet("Retry on connection errors")),
        )
        .children(state.last_error.as_ref().map(|error| {
            ui::frame(Color::rgb(60, 30, 30), Some((2.0, Color::rgb(200, 80, 80))), 12.0)
                .rounded(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(heading("⚠ Last Error", 16.0, Color::rgb(255, 150, 150)))
                .child(num(error.clone(), 13.0, Color::rgb(255, 180, 180)))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(status: SenderStatus) -> SenderState {
        let mut state = SenderState::new("10.0.0.2:5555".to_string());
        state.status = status;
        state
    }

    #[test]
    fn status_line_shows_the_target_while_it_connects() {
        let (_, text, color) = status_line(&state(SenderStatus::ConnectingToReceiver));
        assert_eq!(text, "Connecting to receiver at 10.0.0.2:5555...");
        assert_eq!(color, YELLOW);
    }

    #[test]
    fn status_line_shows_the_rate_while_it_streams() {
        let (_, text, color) = status_line(&state(SenderStatus::Streaming {
            hz: 60,
            frames_sent: 1200,
        }));
        assert_eq!(text, "Streaming at 60 Hz (1200 frames sent)");
        assert_eq!(color, GREEN);
    }

    #[test]
    fn status_line_shows_the_error() {
        let (_, text, color) = status_line(&state(SenderStatus::Error("no iRacing".into())));
        assert_eq!(text, "Error: no iRacing");
        assert_eq!(color, RED);
    }
}
