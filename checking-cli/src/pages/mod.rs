//! The main window: the connection status, the tab bar and the page of each tab.

mod about;
mod bars;
mod debug;
mod errors;
mod fuel;
mod options;
mod relative;
mod sender;
mod telemetry;

use checking_fuel::AppState;
#[cfg(all(test, feature = "screenshots"))]
use checking_iracingio::ibt::Recording;
use gpui::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tab::{Tab, TabBar};

use crate::app::AppModel;
use crate::ui::{self, CARD_LINE_HEIGHT, Color, GREEN, LIGHT_GRAY, YELLOW, num, text};

const LATEST_RELEASE_PAGE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Fuel,
    Bars,
    Telemetry,
    Debug,
    Sender,
    Options,
    Relative,
    Errors,
    About,
}

impl Page {
    pub const ALL: [Self; 9] = [
        Self::Fuel,
        Self::Bars,
        Self::Telemetry,
        Self::Debug,
        Self::Sender,
        Self::Options,
        Self::Relative,
        Self::Errors,
        Self::About,
    ];

    /// The tab label. The error count is always in the label, also when it is zero. If the label
    /// changed between "Errors" and "Errors (3)", the tab width would change and all tabs in the
    /// row would move.
    pub fn label(self, error_count: usize) -> String {
        match self {
            Self::Fuel => "Fuel".into(),
            Self::Bars => "Bars".into(),
            Self::Telemetry => "Telemetry".into(),
            Self::Debug => "Debug".into(),
            Self::Sender => "Sender".into(),
            Self::Options => "Options".into(),
            Self::Relative => "Relative".into(),
            Self::Errors => format!("Errors ({error_count})"),
            Self::About => "About".into(),
        }
    }
}

pub struct MainView {
    model: Entity<AppModel>,
    page: Page,
    /// The scroll position of each page, in the order of [`Page::ALL`].
    scroll: [ScrollHandle; Page::ALL.len()],
    bars: bars::BarsPage,
    telemetry: Entity<telemetry::TelemetryPage>,
    options: options::OptionsPage,
    pit_now_hold: fuel::PitNowHold,
}

impl MainView {
    pub fn new(model: Entity<AppModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        let bars = bars::BarsPage::new(model.clone(), cx);
        let telemetry = cx.new(|cx| telemetry::TelemetryPage::new(model.clone(), window, cx));
        let options = options::OptionsPage::new(model.clone(), window, cx);
        Self {
            model,
            page: Page::Fuel,
            scroll: Default::default(),
            bars,
            telemetry,
            options,
            pit_now_hold: fuel::PitNowHold::default(),
        }
    }

    /// Opens the Telemetry page with a recording that is not in a file.
    #[cfg(all(test, feature = "screenshots"))]
    pub fn show_recording(
        &mut self,
        file_name: &str,
        recording: Recording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = Page::Telemetry;
        self.telemetry.update(cx, |telemetry, cx| {
            telemetry.show_recording(file_name, recording, window, cx)
        });
        cx.notify();
    }
}

/// The status text of the main window while no sender is connected.
fn disconnected_text(has_old_data: bool, listen_address: &str) -> String {
    if has_old_data {
        return "Disconnected. The app shows the last data that it received.".to_string();
    }
    let action = if cfg!(windows) {
        "Start iRacing and get in the car"
    } else {
        "Start checking on the PC that runs iRacing, and see the Sender page for its settings"
    };
    format!("Waiting for telemetry on {listen_address}. {action}.")
}

/// The lap of the player and the leader, at the right end of the status row.
fn lap_text(state: &AppState) -> String {
    let gap = match state.laps_down {
        0 => "On the lead lap".to_string(),
        1 => "1 lap down".to_string(),
        laps => format!("{laps} laps down"),
    };
    format!(
        "Lap {} | Leader: lap {} | {gap}",
        state.current_lap, state.latest_frame.leader_lap
    )
}

fn render_connection_status(state: &AppState, listen_address: &str) -> impl IntoElement {
    let fill = if state.connected {
        Color::rgb(20, 60, 30)
    } else {
        Color::rgb(60, 50, 20)
    };
    // Both states use one row with a fixed height, so that a connect or disconnect does not move
    // the tab bar and the page below.
    let row = div()
        .h(px(CARD_LINE_HEIGHT))
        .flex()
        .items_center()
        .justify_between();
    let row = if state.connected {
        row.child(num(
            format!(
                "Connected - {} Hz | Latency: {} ms",
                state.current_hz, state.latency_ms
            ),
            14.0,
            GREEN,
        ))
        .child(num(lap_text(state), 14.0, LIGHT_GRAY))
    } else {
        row.child(text(
            disconnected_text(state.frame_count > 0, listen_address),
            14.0,
            YELLOW,
        ))
    };
    ui::frame(fill, None, 10.0).rounded(px(6.0)).child(row)
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.clone();
        let state_handle = model.read(cx).state.clone();
        let config = model.read(cx).config.clone();

        let (status, tab_bar_errors, page) = {
            let state = state_handle.lock().unwrap();
            let status =
                render_connection_status(&state, &config.listen_address).into_any_element();
            let error_count = state.parse_errors.len();
            let page = match self.page {
                Page::Fuel => fuel::render(
                    &state,
                    config.extra_liters,
                    config.fuel_tank_pct,
                    &mut self.pit_now_hold,
                )
                .into_any_element(),
                Page::Bars => self.bars.render(config.arb, window, cx).into_any_element(),
                Page::Telemetry => self.telemetry.clone().into_any_element(),
                Page::Debug => debug::render(&state).into_any_element(),
                Page::Sender => {
                    let sender = model.read(cx).sender_state.lock().unwrap().clone();
                    sender::render(&sender).into_any_element()
                }
                Page::Options => self.options.render(&config, window, cx).into_any_element(),
                Page::Relative => {
                    relative::render(&state, &config.relative, &model).into_any_element()
                }
                Page::Errors => errors::render(&state, &model).into_any_element(),
                Page::About => about::render().into_any_element(),
            };
            (status, error_count, page)
        };

        let selected = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0);
        let tab_bar = TabBar::new("pages")
            .selected_index(selected)
            .children(Page::ALL.map(|p| Tab::new().label(p.label(tab_bar_errors))))
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                this.page = Page::ALL[*index];
                if this.page == Page::Telemetry {
                    this.telemetry
                        .update(cx, |telemetry, cx| telemetry.open(window, cx));
                }
                cx.notify();
            }));
        // At the end of the tab bar, the button does not move the page when it appears.
        let tab_bar = match &model.read(cx).newer_version {
            Some(version) => tab_bar.suffix(
                Button::new("open-latest-release")
                    .primary()
                    .label(format!("Get {version}"))
                    .on_click(|_, _, cx| cx.open_url(LATEST_RELEASE_PAGE)),
            ),
            None => tab_bar,
        };

        div()
            .size_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .text_size(px(14.0))
            .child(status)
            .child(tab_bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id(("page", selected))
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll[selected])
                            .pt(px(4.0))
                            .child(page),
                    )
                    .vertical_scrollbar(&self.scroll[selected]),
            )
            .font_weight(FontWeight::NORMAL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_tab_label_always_has_the_count() {
        assert_eq!(Page::Errors.label(0), "Errors (0)");
        assert_eq!(Page::Errors.label(12), "Errors (12)");
        assert_eq!(Page::Fuel.label(12), "Fuel");
    }

    #[test]
    fn disconnected_text_tells_if_the_data_is_old() {
        let waiting = disconnected_text(false, "0.0.0.0:6000");
        assert!(waiting.contains("0.0.0.0:6000"), "{waiting}");
        assert_eq!(
            disconnected_text(true, "0.0.0.0:6000"),
            "Disconnected. The app shows the last data that it received."
        );
    }

    #[test]
    fn lap_text_names_the_gap() {
        let mut state = AppState::new();
        state.current_lap = 12;
        state.latest_frame.leader_lap = 14;
        for (laps_down, text) in [
            (0, "Lap 12 | Leader: lap 14 | On the lead lap"),
            (1, "Lap 12 | Leader: lap 14 | 1 lap down"),
            (2, "Lap 12 | Leader: lap 14 | 2 laps down"),
        ] {
            state.laps_down = laps_down;
            assert_eq!(lap_text(&state), text);
        }
    }
}
