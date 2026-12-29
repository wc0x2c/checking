//! The cards that the Fuel tab and the overlays both show: the metric card, the fuel to add card and
//! the LAPS LEFT card.
//!
//! Each card has a fixed size. All its text lines come from the data, and the Fuel tab shows many
//! cards in one row. If a card got its size from its text, the row would move in almost each
//! frame.

use gpui::{Div, FontWeight, IntoElement, ParentElement, Styled, div, px, relative};

use crate::strategy::{StrategyAnalysis, StrategyOutcome};
use crate::ui::{
    self, AVG_COLOR, BLACK, CARD_BORDER_COLOR, CARD_LINE_HEIGHT, CAUTION_TEXT_COLOR, CardFill,
    Color, GRAY, LOW_COLOR, MAX_COLOR, PUSH_COLOR, SUCCESS_TEXT_COLOR, WARNING_TEXT_COLOR, WHITE,
    dash_or, fraction_of, num, text,
};

/// Font size for the large number on a LAPS LEFT card. The Fuel tab has many cards in one row. An
/// overlay has only one card, so its number can be larger.
pub const LAPS_LEFT_SIZE_TAB: f32 = 32.0;
pub const LAPS_LEFT_SIZE_OVERLAY: f32 = 42.0;

/// Width of a LAPS LEFT card. It holds [`LAPS_LEFT_DETAIL_CHARS`] monospace characters at
/// [`LAPS_LEFT_DETAIL_SIZE`] without wrapping, with some extra space for font rounding.
pub const LAPS_LEFT_CARD_WIDTH: f32 = 260.0;

/// Font size for the pit line and the spare or short line. Monospace is wider than the proportional
/// font and these lines do not wrap, so this is smaller than the body text.
pub const LAPS_LEFT_DETAIL_SIZE: f32 = 11.0;

/// Total inner height of a LAPS LEFT card: the title, the large value, the pit row and the spare or
/// short row. The space for the last two rows is always kept.
pub const LAPS_LEFT_CARD_HEIGHT: f32 = 108.0;

/// Inner width of a metric card. Monospace digits are wider than proportional digits.
pub const METRIC_CARD_WIDTH: f32 = 250.0;

/// Inner height of a metric card: the title, the value and the progress bar row.
pub const METRIC_CARD_HEIGHT: f32 = 96.0;

/// Height of the progress bar row in a metric card.
pub const PROGRESS_BAR_ROW_HEIGHT: f32 = 24.0;

/// Column width for the strategy grid on the FUEL TO ADD card. It fits the `{:.3}` L/Lap values,
/// which are the longest cells.
const STRATEGY_GRID_COL_WIDTH: f32 = 42.0;

/// Inner width of the fuel to add card. It is fixed, so that the card fits in the row of cards on
/// the Fuel tab.
pub const FUEL_TO_ADD_CARD_WIDTH: f32 = 250.0;

/// Horizontal inner margin of the fuel to add card.
pub const FUEL_TO_ADD_CARD_MARGIN_X: f32 = 16.0;

/// Number of characters in a LAPS LEFT detail line.
///
/// Each detail string is padded to this number of characters. In a monospace font, all strings then
/// have the same pixel width. The value is the length of the longest line that the card can show
/// with the largest possible values: `"Spare: +999.9L (+999.9L over reserve)"`.
pub const LAPS_LEFT_DETAIL_CHARS: usize = 37;

/// The name and color of each fuel rate, from the lowest fuel use to the highest.
pub const CARD_RATES: [(&str, Color); 4] = [
    ("LOW", LOW_COLOR),
    ("AVG", AVG_COLOR),
    ("PUSH", PUSH_COLOR),
    ("MAX", MAX_COLOR),
];

/// Pads a detail line to [`LAPS_LEFT_DETAIL_CHARS`], so that all variants have the same width.
/// Longer strings are not truncated, because that can hide an important value. A test fails
/// instead.
fn pad_detail(text: String) -> String {
    format!("{text:<LAPS_LEFT_DETAIL_CHARS$}")
}

/// When to pit. If no stop is necessary but the fuel is still short, how much fuel to add. `None`
/// means that this strategy has nothing to show. The caller still keeps the row.
pub fn laps_left_pit_text(outcome: &StrategyOutcome) -> Option<String> {
    match outcome.pit_lap {
        Some(pit_lap) => Some(pad_detail(format!(
            "Pit L{pit_lap} | +{:.1}L",
            outcome.fuel_at_first_stop.unwrap_or(0.0),
        ))),
        None if outcome.fuel_to_add_now > 0.0 => Some(pad_detail(format!(
            "Fuel Add: +{:.1}L",
            outcome.fuel_to_add_now
        ))),
        None => None,
    }
}

/// The surplus or shortfall line, and its color.
///
/// This is the margin on the fuel in the car, without a stop. When a reserve is set, the line shows
/// both values, because "+4.7L spare" alone does not tell if the reserve is already subtracted.
/// `margin_without_stopping` does not include the reserve.
pub fn laps_left_margin_text(outcome: &StrategyOutcome, reserve: f32) -> (String, Color) {
    if outcome.finishes_without_stopping {
        let text = if reserve > 0.0 {
            format!(
                "Spare: +{:.1}L (+{:.1}L over reserve)",
                outcome.margin_without_stopping + reserve,
                outcome.margin_without_stopping,
            )
        } else {
            format!("Spare: +{:.1}L", outcome.margin_without_stopping)
        };
        return (pad_detail(text), SUCCESS_TEXT_COLOR);
    }

    let short = outcome.margin_without_stopping.abs();
    // A shortfall that is smaller than the reserve does not mean that the fuel runs out. The car
    // gets to the flag and uses part of the reserve. A red "Short" would be a false alarm.
    let (text, color) = if reserve > 0.0 && short <= reserve {
        (
            format!("Into reserve: {:.1}L left at flag", reserve - short),
            CAUTION_TEXT_COLOR,
        )
    } else if reserve > 0.0 {
        (
            format!("Short: {short:.1}L ({:.1}L to dry)", short - reserve),
            WARNING_TEXT_COLOR,
        )
    } else {
        (format!("Short: {short:.1}L"), WARNING_TEXT_COLOR)
    };
    (pad_detail(text), color)
}

/// One LAPS LEFT card body for the Fuel tab: the number of laps for the fuel of this strategy, when
/// to pit and if the car gets to the flag. The caller draws the frame around it.
///
/// The overlay uses [`render_laps_left_overlay_card`]. The overlay shows the fuel margin and no pit
/// line, because in the car the driver wants to know if the fuel is sufficient.
pub fn render_laps_left_card(
    label: &str,
    outcome: Option<&StrategyOutcome>,
    color: Color,
    pit_text_color: Color,
    value_size: f32,
    // The safety reserve from the config, so that the card can tell if its values include it.
    reserve: f32,
) -> Div {
    let laps = outcome.map_or(0.0, |o| o.laps_on_current_fuel);
    let pit_text = outcome.and_then(laps_left_pit_text);
    let margin_text = outcome.map(|o| laps_left_margin_text(o, reserve));

    div()
        .flex()
        .flex_col()
        .w(px(LAPS_LEFT_CARD_WIDTH))
        .h(px(LAPS_LEFT_CARD_HEIGHT))
        .overflow_hidden()
        .child(text(label.to_string(), 12.0, GRAY))
        .child(num(format!("{laps:.1}"), value_size, color).font_weight(FontWeight::BOLD))
        .child(ui::reserved_row(
            CARD_LINE_HEIGHT,
            pit_text.map(|t| num(t, LAPS_LEFT_DETAIL_SIZE, pit_text_color).whitespace_nowrap()),
        ))
        .child(ui::reserved_row(
            CARD_LINE_HEIGHT,
            margin_text.map(|(t, c)| num(t, LAPS_LEFT_DETAIL_SIZE, c).whitespace_nowrap()),
        ))
}

/// The status line of a LAPS LEFT overlay card, and its color.
pub fn laps_left_overlay_status(
    can_finish: bool,
    fuel_margin: f32,
    extra_liters: f32,
) -> (String, Color) {
    // Total extra fuel: the usable margin and the reserve from `extra_liters`.
    let total_extra_fuel = fuel_margin + extra_liters;
    let text = match (can_finish, extra_liters > 0.0) {
        (true, true) => format!("✔ +{total_extra_fuel:.1}L (+{fuel_margin:.1}L margin)"),
        (true, false) => format!("✔ +{fuel_margin:.1}L"),
        (false, true) => format!(
            "Short {:.1}L ({extra_liters:.1}L margin)",
            fuel_margin.abs()
        ),
        (false, false) => format!("Short {:.1}L", fuel_margin.abs()),
    };
    let color = if can_finish {
        SUCCESS_TEXT_COLOR
    } else {
        WARNING_TEXT_COLOR
    };
    (text, color)
}

/// A LAPS LEFT overlay card: the laps on the current fuel and the fuel margin at the flag.
pub fn render_laps_left_overlay_card(
    label: &str,
    laps: f32,
    status: (String, Color),
    color: Color,
    fill: CardFill,
) -> Div {
    let (status_text, status_color) = status;
    ui::frame(fill.card_background(), Some((2.0, color)), 12.0)
        .flex()
        .flex_col()
        .child(text(label.to_string(), 12.0, GRAY).whitespace_nowrap())
        .child(
            num(format!("{laps:>5.1}"), LAPS_LEFT_SIZE_OVERLAY, color)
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
    /// The Fuel tab and the overlay both use this function, so that they show the same values.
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

/// The color of the fuel to add card: the color of the highest rate whose fuel to add is below the
/// fuel that the pit menu adds. Gray when the pit menu adds less than all rates need.
pub fn fuel_to_add_color(pit_sv_fuel: f32, rates: &[CardRate; 4]) -> Color {
    rates
        .iter()
        .zip(CARD_RATES)
        .rev()
        .find(|(rate, _)| pit_sv_fuel > rate.fuel_to_add)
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
    fill: CardFill,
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

    ui::frame(fill.card_background(), Some((2.0, CARD_BORDER_COLOR)), 0.0)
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
    fill: CardFill,
) -> impl IntoElement {
    ui::frame(fill.card_background(), Some((2.0, CARD_BORDER_COLOR)), 16.0).child(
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

use gpui::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(
        pit_lap: Option<i32>,
        fuel_to_add_now: f32,
        finishes: bool,
        margin: f32,
    ) -> StrategyOutcome {
        StrategyOutcome {
            label: "AVG".to_string(),
            fuel_per_lap: 2.5,
            margin_without_stopping: margin,
            finishes_without_stopping: finishes,
            laps_on_current_fuel: 12.3,
            fuel_to_add_now,
            fuel_at_first_stop: pit_lap.map(|_| 34.5),
            pit_lap,
        }
    }

    /// The card width holds [`LAPS_LEFT_DETAIL_CHARS`] characters. Each detail line has exactly
    /// that length, also with the largest values, so the card never changes size with its data.
    #[test]
    fn detail_lines_have_one_fixed_length() {
        // Each shown value, with the reserve added, is at most 999.9 L.
        let extremes = [
            outcome(Some(999), 0.0, false, -999.4),
            outcome(Some(1), 0.0, true, 999.4),
            outcome(None, 999.9, false, -999.4),
            outcome(None, 0.0, true, 999.4),
            outcome(None, 0.0, false, -0.4),
        ];
        for o in &extremes {
            if let Some(pit) = laps_left_pit_text(o) {
                assert_eq!(pit.chars().count(), LAPS_LEFT_DETAIL_CHARS, "{pit:?}");
            }
            for reserve in [0.0, 0.5] {
                let (margin, _) = laps_left_margin_text(o, reserve);
                assert_eq!(margin.chars().count(), LAPS_LEFT_DETAIL_CHARS, "{margin:?}");
            }
        }
    }

    #[test]
    fn pit_text_is_empty_without_a_stop_or_a_splash() {
        assert_eq!(laps_left_pit_text(&outcome(None, 0.0, true, 3.0)), None);
        assert!(
            laps_left_pit_text(&outcome(None, 2.0, false, -2.0))
                .unwrap()
                .starts_with("Fuel Add: +2.0L")
        );
        assert!(
            laps_left_pit_text(&outcome(Some(18), 0.0, false, -4.0))
                .unwrap()
                .starts_with("Pit L18 | +34.5L")
        );
    }

    #[test]
    fn a_shortfall_inside_the_reserve_is_a_caution() {
        let (text, color) = laps_left_margin_text(&outcome(None, 0.3, false, -0.3), 0.5);
        assert!(
            text.starts_with("Into reserve: 0.2L left at flag"),
            "{text}"
        );
        assert_eq!(color, CAUTION_TEXT_COLOR);
    }

    #[test]
    fn a_shortfall_past_the_reserve_is_a_warning() {
        let (text, color) = laps_left_margin_text(&outcome(None, 2.0, false, -2.0), 0.5);
        assert!(text.starts_with("Short: 2.0L (1.5L to dry)"), "{text}");
        assert_eq!(color, WARNING_TEXT_COLOR);
        let (text, _) = laps_left_margin_text(&outcome(None, 2.0, false, -2.0), 0.0);
        assert!(text.starts_with("Short: 2.0L"), "{text}");
    }

    #[test]
    fn a_spare_shows_the_gross_and_the_net_value() {
        let (text, color) = laps_left_margin_text(&outcome(None, 0.0, true, 4.2), 0.5);
        assert!(
            text.starts_with("Spare: +4.7L (+4.2L over reserve)"),
            "{text}"
        );
        assert_eq!(color, SUCCESS_TEXT_COLOR);
    }

    #[test]
    fn overlay_status_covers_each_case() {
        assert_eq!(
            laps_left_overlay_status(true, 1.0, 0.5).0,
            "✔ +1.5L (+1.0L margin)"
        );
        assert_eq!(laps_left_overlay_status(true, 1.0, 0.0).0, "✔ +1.0L");
        assert_eq!(
            laps_left_overlay_status(false, -2.0, 0.5).0,
            "Short 2.0L (0.5L margin)"
        );
        assert_eq!(laps_left_overlay_status(false, -2.0, 0.0).0, "Short 2.0L");
        assert_eq!(
            laps_left_overlay_status(false, -2.0, 0.0).1,
            WARNING_TEXT_COLOR
        );
    }

    #[test]
    fn fuel_to_add_color_is_the_highest_covered_rate() {
        let rates = [10.0, 20.0, 30.0, 40.0].map(|fuel_to_add| CardRate {
            fuel_to_add,
            ..CardRate::default()
        });
        assert_eq!(fuel_to_add_color(5.0, &rates), GRAY);
        assert_eq!(fuel_to_add_color(25.0, &rates), AVG_COLOR);
        assert_eq!(fuel_to_add_color(45.0, &rates), MAX_COLOR);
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
                    assert_eq!(
                        rate.fuel_to_add > 0.0,
                        o.pit_lap.is_some(),
                        "{scenario:?} {name}"
                    );
                }
            }
        }
    }
}
