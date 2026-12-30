//! The cards of the overlays: the metric card, the fuel to add card and the LAPS LEFT card.
//!
//! The text of a card does not change its size. Otherwise, the overlay window would resize in
//! almost each frame.

use gpui::{
    Div, FontWeight, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder as _, px,
    relative,
};

use crate::strategy::StrategyAnalysis;
use crate::ui::{
    self, AVG_COLOR, BLACK, CARD_BORDER_COLOR, Color, GRAY, LOW_COLOR, MAX_COLOR, PUSH_COLOR,
    SUCCESS_TEXT_COLOR, WARNING_TEXT_COLOR, WHITE, dash_or, fraction_of, num, text,
};

/// Font size for the large number on a LAPS LEFT card.
const LAPS_LEFT_SIZE: f32 = 42.0;

/// Inner width of a metric card. Monospace digits are wider than proportional digits.
pub const METRIC_CARD_WIDTH: f32 = 250.0;

/// Inner height of a metric card: the title, the value and the progress bar row.
pub const METRIC_CARD_HEIGHT: f32 = 96.0;

/// Height of the progress bar row in a metric card.
pub const PROGRESS_BAR_ROW_HEIGHT: f32 = 24.0;

/// Column width for the strategy grid on the FUEL TO ADD card. It fits the `{:.3}` L/Lap values,
/// which are the longest cells.
const STRATEGY_GRID_COL_WIDTH: f32 = 42.0;

/// Inner width of the fuel to add card.
pub const FUEL_TO_ADD_CARD_WIDTH: f32 = 250.0;

/// Horizontal inner margin of the fuel to add card.
pub const FUEL_TO_ADD_CARD_MARGIN_X: f32 = 16.0;

/// The name and color of each fuel rate, from the lowest fuel use to the highest.
pub const CARD_RATES: [(&str, Color); 4] = [
    ("LOW", LOW_COLOR),
    ("AVG", AVG_COLOR),
    ("PUSH", PUSH_COLOR),
    ("MAX", MAX_COLOR),
];

/// The status line of a LAPS LEFT overlay card, and its color. `fuel_margin` is the fuel at the
/// flag above the fuel reserve. It is `None` before there is a fuel rate.
///
/// The text must stay short. The card cuts off a text that is wider than the number above it.
pub fn laps_left_overlay_status(fuel_margin: Option<f32>) -> (String, Color) {
    match fuel_margin {
        Some(margin) if margin >= 0.0 => (format!("✔ +{margin:.1} L"), SUCCESS_TEXT_COLOR),
        Some(margin) => (format!("Short {:.1} L", margin.abs()), WARNING_TEXT_COLOR),
        None => ("No lap data".to_string(), GRAY),
    }
}

/// A LAPS LEFT overlay card: the laps on the current fuel and the fuel margin at the flag.
pub fn render_laps_left_overlay_card(
    label: &str,
    laps: Option<f32>,
    status: (String, Color),
    color: Color,
) -> Div {
    let (status_text, status_color) = status;
    let laps = laps.map_or("-".to_string(), |laps| format!("{laps:.1}"));
    ui::frame(ui::overlay_card_background(), Some((2.0, color)), 12.0)
        .flex()
        .flex_col()
        .child(text(label.to_string(), 12.0, GRAY).whitespace_nowrap())
        .child(
            num(format!("{laps:>5}"), LAPS_LEFT_SIZE, color)
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap(),
        )
        // The status text changes length. With no width of its own, it does not change the width
        // of the card, and the overlay window does not resize.
        .child(
            text(status_text, 13.0, status_color)
                .whitespace_nowrap()
                .w_0()
                .min_w_full()
                .overflow_hidden(),
        )
}

/// The values of one fuel rate on the fuel to add card. A value of 0 means that the rate is not
/// known, and the card shows no marker and a dash.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CardRate {
    /// Liters to set in the pit menu for the first stop at this rate. 0 when no stop is necessary.
    pub fuel_to_add: f32,
    pub fuel_per_lap: f32,
    /// Number of laps that the current fuel is sufficient for at this rate.
    pub laps_on_fuel: f32,
}

impl CardRate {
    /// Takes the values of the card from the strategy analysis, in the order LOW, AVG, PUSH, MAX.
    pub fn from_analysis(analysis: &StrategyAnalysis) -> [Self; 4] {
        CARD_RATES.map(|(name, _)| {
            analysis
                .outcomes
                .iter()
                .find(|o| o.label == name)
                .map_or_else(Self::default, |o| Self {
                    fuel_to_add: o.fuel_at_first_stop.unwrap_or(0.0),
                    fuel_per_lap: o.fuel_per_lap,
                    laps_on_fuel: o.laps_on_current_fuel,
                })
        })
    }
}

/// The color of the fuel to add card: the color of the highest known rate that the fuel in the pit
/// menu is sufficient for. Gray when it is sufficient for no rate.
pub fn fuel_to_add_color(pit_sv_fuel: f32, rates: &[CardRate; 4]) -> Color {
    rates
        .iter()
        .zip(CARD_RATES)
        .rev()
        .find(|(rate, _)| rate.fuel_per_lap > 0.0 && pit_sv_fuel >= rate.fuel_to_add)
        .map_or(GRAY, |(_, (_, color))| color)
}

/// Height of the bars on the fuel to add card.
const FUEL_BAR_HEIGHT: f32 = 16.0;

/// Height of the strategy markers below the fuel to add bar.
const FUEL_MARKER_HEIGHT: f32 = 8.0;

/// Renders the fuel to add card with a marker for each rate. `rates` are in the order LOW, AVG,
/// PUSH, MAX.
pub fn render_fuel_to_add_card(
    pit_sv_fuel: f32,
    fuel_level: f32,
    fuel_capacity: f32,
    rates: &[CardRate; 4],
) -> Div {
    let current_color = fuel_to_add_color(pit_sv_fuel, rates);
    let fuel_level_pct = fraction_of(fuel_level, fuel_capacity);
    let fuel_add_pct = fraction_of(pit_sv_fuel, fuel_capacity);
    // The part of the bar that the pit menu cannot fill, because the tank already holds fuel.
    let max_fillable_pct = fraction_of(fuel_capacity - fuel_level, fuel_capacity);

    let mut add_bar = div()
        .relative()
        .w_full()
        .h(px(FUEL_BAR_HEIGHT + FUEL_MARKER_HEIGHT))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(FUEL_BAR_HEIGHT))
                .bg(BLACK)
                .rounded(px(2.0))
                .overflow_hidden()
                .when(fuel_capacity > 0.0, |bar| {
                    bar.child(
                        div()
                            .absolute()
                            .top_0()
                            .h_full()
                            .left(relative(max_fillable_pct))
                            .w(relative(1.0 - max_fillable_pct))
                            .bg(Color::gray(50)),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(relative(fuel_add_pct))
                        .bg(current_color),
                )
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(text(
                            format!("{pit_sv_fuel:.1} L / {fuel_capacity:.1} L"),
                            12.0,
                            WHITE,
                        )),
                ),
        );
    if fuel_capacity > 0.0 {
        for (rate, (_, color)) in rates.iter().zip(CARD_RATES) {
            if rate.fuel_to_add > 0.0 {
                add_bar = add_bar.child(
                    div()
                        .absolute()
                        .top(px(FUEL_BAR_HEIGHT))
                        .left(relative(fraction_of(rate.fuel_to_add, fuel_capacity)))
                        .ml(px(-2.0))
                        .w(px(4.0))
                        .h(px(FUEL_MARKER_HEIGHT))
                        .bg(color),
                );
            }
        }
    }

    let cell = |content: Div| div().w(px(STRATEGY_GRID_COL_WIDTH)).child(content);
    let header = div()
        .flex()
        .gap(px(6.0))
        .child(cell(text("", 10.0, GRAY)))
        .child(cell(text("Laps", 10.0, GRAY)))
        .child(cell(text("L/Lap", 10.0, GRAY)))
        .child(cell(text("Full", 10.0, GRAY)));
    let rows = rates.iter().zip(CARD_RATES).map(|(rate, (name, color))| {
        let laps = rate.laps_on_fuel;
        let per_lap = rate.fuel_per_lap;
        div()
            .flex()
            .gap(px(6.0))
            .child(cell(text(name, 10.0, color).font_weight(FontWeight::BOLD)))
            .child(cell(num(
                dash_or(laps > 0.0, || format!("{laps:.1}")),
                10.0,
                WHITE,
            )))
            .child(cell(num(
                dash_or(per_lap > 0.0, || format!("{per_lap:.3}")),
                10.0,
                color,
            )))
            .child(cell(num(
                dash_or(per_lap > 0.0, || format!("{:.1}", fuel_capacity / per_lap)),
                10.0,
                color,
            )))
    });

    ui::frame(
        ui::overlay_card_background(),
        Some((2.0, CARD_BORDER_COLOR)),
        0.0,
    )
    .pt(px(16.0))
    .pb(px(24.0))
    .px(px(FUEL_TO_ADD_CARD_MARGIN_X))
    .child(
        div()
            .w(px(FUEL_TO_ADD_CARD_WIDTH))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(num(
                format!("FUEL TO ADD ({fuel_capacity:.2} L)"),
                12.0,
                GRAY,
            ))
            .child(
                num(format!("{pit_sv_fuel:.2} L"), 32.0, current_color)
                    .font_weight(FontWeight::BOLD),
            )
            .child(ui::progress_bar(
                fuel_level_pct,
                format!("{fuel_level:.1} L / {fuel_capacity:.1} L"),
                current_color,
                FUEL_BAR_HEIGHT,
            ))
            .child(add_bar)
            .child(
                div()
                    .mt(px(8.0))
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(header)
                    .children(rows),
            ),
    )
}

/// A metric card: a title, a large value and an optional progress bar `(fraction, text, color)`.
/// The space for the bar row is always kept, so a card without a bar has the same height.
pub fn render_metric_card(
    title: &str,
    value: String,
    color: Color,
    progress_bar: Option<(f32, String, Color)>,
) -> impl IntoElement {
    ui::frame(
        ui::overlay_card_background(),
        Some((2.0, CARD_BORDER_COLOR)),
        16.0,
    )
    .child(
        div()
            .w(px(METRIC_CARD_WIDTH))
            .h(px(METRIC_CARD_HEIGHT))
            .flex()
            .flex_col()
            .child(text(title.to_string(), 12.0, GRAY))
            .child(
                num(value, 32.0, color)
                    .font_weight(FontWeight::BOLD)
                    .whitespace_nowrap(),
            )
            .child(div().mt(px(4.0)).child(ui::reserved_row(
                PROGRESS_BAR_ROW_HEIGHT,
                progress_bar.map(|(f, label, c)| ui::progress_bar(f, label, c, 18.0)),
            ))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_status_covers_each_case() {
        for (margin, text, color) in [
            (Some(1.0), "✔ +1.0 L", SUCCESS_TEXT_COLOR),
            (Some(-2.0), "Short 2.0 L", WARNING_TEXT_COLOR),
            (None, "No lap data", GRAY),
        ] {
            assert_eq!(laps_left_overlay_status(margin), (text.to_string(), color));
        }
    }

    #[test]
    fn fuel_to_add_color_is_the_highest_covered_rate() {
        let rates = [10.0, 20.0, 30.0, 40.0].map(|fuel_to_add| CardRate {
            fuel_to_add,
            fuel_per_lap: 2.5,
            ..CardRate::default()
        });
        assert_eq!(fuel_to_add_color(5.0, &rates), GRAY);
        assert_eq!(fuel_to_add_color(25.0, &rates), AVG_COLOR);
        assert_eq!(fuel_to_add_color(20.0, &rates), AVG_COLOR);
        assert_eq!(fuel_to_add_color(45.0, &rates), MAX_COLOR);
    }

    #[test]
    fn fuel_to_add_color_ignores_unknown_rates() {
        assert_eq!(fuel_to_add_color(30.0, &[CardRate::default(); 4]), GRAY);
        // All rates finish with no stop.
        let no_stop = CardRate {
            fuel_per_lap: 2.5,
            ..CardRate::default()
        };
        assert_eq!(fuel_to_add_color(0.0, &[no_stop; 4]), MAX_COLOR);
    }

    const CARD_CAP: f32 = 60.0;
    const CARD_MARGIN: f32 = 0.5;

    const ALL_SCENARIOS: [crate::scenario::Scenario; 7] = [
        crate::scenario::Scenario::MidRace,
        crate::scenario::Scenario::Marginal,
        crate::scenario::Scenario::LongRun,
        crate::scenario::Scenario::NoData,
        crate::scenario::Scenario::Timed,
        crate::scenario::Scenario::Yellow,
        crate::scenario::Scenario::Urgent,
    ];

    #[test]
    fn card_rates_are_empty_without_lap_data() {
        let state = crate::scenario::Scenario::NoData.build();
        let analysis = crate::strategy::analyze(&state, CARD_MARGIN, CARD_CAP);
        assert_eq!(CardRate::from_analysis(&analysis), [CardRate::default(); 4]);
    }

    /// The card shows the pit menu fill of each outcome, in the order LOW, AVG, PUSH, MAX.
    #[test]
    fn card_rates_follow_the_outcomes_in_order() {
        for scenario in ALL_SCENARIOS {
            let state = scenario.build();
            let analysis = crate::strategy::analyze(&state, CARD_MARGIN, CARD_CAP);
            let rates = CardRate::from_analysis(&analysis);

            for (rate, (name, _)) in rates.iter().zip(CARD_RATES) {
                match analysis.outcomes.iter().find(|o| o.label == name) {
                    Some(o) => {
                        assert_eq!(rate.fuel_to_add, o.fuel_at_first_stop.unwrap_or(0.0));
                        assert_eq!(rate.fuel_per_lap, o.fuel_per_lap);
                        assert_eq!(rate.laps_on_fuel, o.laps_on_current_fuel);
                    }
                    None => assert_eq!(*rate, CardRate::default(), "{scenario:?} {name}"),
                }
            }
        }
    }

    /// The fill is a value for the pit menu, so it is never more than the tank holds, and it is
    /// 0 only when the rate needs no stop.
    #[test]
    fn card_fuel_to_add_fits_the_tank() {
        for scenario in ALL_SCENARIOS {
            let state = scenario.build();
            let analysis = crate::strategy::analyze(&state, CARD_MARGIN, CARD_CAP);
            let rates = CardRate::from_analysis(&analysis);

            for (rate, (name, _)) in rates.iter().zip(CARD_RATES) {
                assert!(
                    (0.0..=CARD_CAP).contains(&rate.fuel_to_add),
                    "{scenario:?} {name}: {}",
                    rate.fuel_to_add
                );
                if let Some(o) = analysis.outcomes.iter().find(|o| o.label == name) {
                    let (pit_lap, _) =
                        state.calculate_pit_strategy(o.fuel_per_lap, CARD_CAP, CARD_MARGIN);
                    assert_eq!(rate.fuel_to_add > 0.0, pit_lap > 0, "{scenario:?} {name}");
                }
            }
        }
    }
}
