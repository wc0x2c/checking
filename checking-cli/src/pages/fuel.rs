//! The Fuel page: the status cards, the strategy cards, the fuel use chart, the stint timeline and
//! the lap table.
//!
//! All fuel and pit values come from `strategy::analyze`. The overlays use the same function. Read
//! the values from the analysis, and do not calculate them again here.
//!
//! Each section keeps its space when it has no data. Thus, when telemetry arrives during a race, the
//! text on the page changes but nothing moves.

use checking_fuel::{AppState, SimulationResult};
use gpui::{Div, FontWeight, IntoElement, ParentElement, Styled, canvas, div, px};

use crate::cards::{self, CardRate, LAPS_LEFT_SIZE_TAB};
use crate::overlay::laps_remaining_text;
use crate::strategy::StrategyOutcome;
use crate::ui::paint::{Anchor, Painter, edges, pt, rect};
use crate::ui::plot::{self, LapChart, Marker, Series};
use crate::ui::{
    self, AVG_COLOR, CAUTION_TEXT_COLOR, CardFill, Color, GRAY, HEADER_TEXT_COLOR, LOW_COLOR,
    MAX_COLOR, PIT_COLOR, PUSH_COLOR, RED, WHITE, num, text,
};

const FILL: CardFill = CardFill::Opaque;

const WARNING_BACKGROUND_COLOR: Color = Color::rgb(80, 20, 20);
const CHART_BACKGROUND_COLOR: Color = Color::rgb(25, 25, 30);
const CHART_STROKE_COLOR: Color = Color::rgb(60, 60, 70);
const WARNING_TEXT_LIGHT_COLOR: Color = Color::rgb(255, 200, 200);
const PUSH_TEXT_COLOR: Color = Color::rgb(255, 150, 150);
const LOW_TEXT_COLOR: Color = Color::rgb(150, 255, 150);
const MAX_TEXT_COLOR: Color = Color::rgb(255, 100, 200);
const CAUTION_TEXT_LIGHT_COLOR: Color = Color::rgb(255, 220, 120);
const SUCCESS_BORDER_COLOR: Color = Color::rgb(100, 255, 120);
const CAUTION_BORDER_COLOR: Color = Color::rgb(255, 200, 50);
const FUEL_LEVEL_BAR_COLOR: Color = Color::rgb(100, 200, 100);
const LAP_PROGRESS_BAR_COLOR: Color = Color::rgb(100, 150, 255);
const PLOT_DARK_PUSH_COLOR: Color = Color::rgb(80, 25, 25);
const PLOT_DARK_LOW_COLOR: Color = Color::rgb(30, 80, 35);

/// The lapped driver warning. The space is kept also when the car is on the lead lap.
const LAPS_DOWN_WARNING_HEIGHT: f32 = 58.0;

/// The fuel use chart. Its "waiting for lap data" placeholder has the same height.
const CHART_HEIGHT: f32 = 280.0;

/// The bottom row of panels (stint timeline and lap table).
const BOTTOM_PANEL_HEIGHT: f32 = 260.0;

/// Width of the stint timeline panel.
const TIMELINE_WIDTH: f32 = 800.0;

/// Number of rows in the lap table.
const LAP_TABLE_ROWS: usize = 20;

/// One strategy row in the stint timeline.
#[derive(Clone, Debug)]
pub struct StintRow {
    pub label: String,
    pub fuel_per_lap: f32,
    pub color: Color,
    /// The lap of each pit stop, in sequence.
    pub pit_laps: Vec<i32>,
    pub stops: i32,
    pub can_finish: bool,
    /// The lap range in which the first stop can move, if there is one.
    pub window: Option<(i32, i32)>,
    /// True for the calculated budget row: the highest fuel rate that keeps the plan. The chart
    /// shows it as a target, not as a strategy that you use.
    pub is_budget: bool,
}

/// The text at the end of a stint timeline row: the stop count, which the driver compares.
pub fn stops_text(can_finish: bool, stops: i32) -> String {
    match (can_finish, stops) {
        (false, _) => "—".to_string(),
        (true, 0) => "NO STOP".to_string(),
        (true, 1) => "1 STOP".to_string(),
        (true, n) => format!("{n} STOPS"),
    }
}

/// The step between two lap ticks: approximately 8 ticks, with steps of 1, 2, 5, 10, 20, 25, 50
/// or 100 laps.
pub fn lap_tick_step(total_laps: i32) -> i32 {
    let step = (total_laps as f32 / 8.0).ceil().max(1.0) as i32;
    [1, 2, 5, 10, 20, 25, 50, 100]
        .into_iter()
        .find(|s| *s >= step)
        .unwrap_or(step)
}

/// The stint lengths of a row: from the current position to each pit lap, and then to the flag.
pub fn stint_edges(current_lap: f32, pit_laps: &[i32], total_laps: i32) -> Vec<f32> {
    std::iter::once(current_lap)
        .chain(pit_laps.iter().map(|l| *l as f32))
        .chain(std::iter::once(total_laps as f32))
        .collect()
}

/// The use marker of a lap in the lap table, from the strategies that count it.
pub fn use_marker(is_avg: bool, is_push: bool, is_low: bool) -> &'static str {
    match (is_avg, is_push, is_low) {
        (true, true, false) => "AVG+PUSH",
        (true, false, true) => "AVG+LOW",
        (true, false, false) => "AVG",
        (false, true, false) => "PUSH",
        (false, false, true) => "LOW",
        _ => "",
    }
}

pub fn render(
    state: &AppState,
    sim_results: Option<&[SimulationResult; 4]>,
    extra_liters: f32,
    fuel_tank_pct: Option<f32>,
) -> impl IntoElement {
    let total_laps = state.get_effective_total_laps();
    let fuel_capacity =
        checking_fuel::get_effective_fuel_capacity(state.get_fuel_capacity(), fuel_tank_pct);
    let analysis = crate::strategy::analyze(state, extra_liters, fuel_capacity);
    let rates = crate::strategy::Rates::from_state(state, total_laps);
    let outcome = |label: &str| analysis.outcomes.iter().find(|o| o.label == label);
    let outcomes = [
        outcome("LOW"),
        outcome("AVG"),
        outcome("PUSH"),
        outcome("MAX"),
    ];

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(render_status_cards(
            state,
            total_laps,
            fuel_capacity,
            &CardRate::from_analysis(&analysis),
        ))
        .child(render_strategy_cards(outcomes, extra_liters))
        .child(render_fuel_rates(&rates, total_laps))
        .child(ui::reserved_row(
            LAPS_DOWN_WARNING_HEIGHT,
            (state.laps_down > 0)
                .then(|| render_laps_down_warning(state.laps_down, analysis.laps_to_go)),
        ))
        .child(render_fuel_chart(state, &rates, total_laps))
        .child(
            div()
                .flex()
                .gap(px(12.0))
                .h(px(BOTTOM_PANEL_HEIGHT))
                .child(div().w(px(TIMELINE_WIDTH)).flex().flex_col().children(
                    render_timeline_panel(
                        state,
                        &analysis,
                        outcomes,
                        sim_results,
                        fuel_capacity,
                        extra_liters,
                    ),
                ))
                .child(render_lap_table(state, total_laps)),
        )
}

fn render_status_cards(
    state: &AppState,
    total_laps: i32,
    fuel_capacity: f32,
    rates: &[CardRate; 4],
) -> Div {
    let fuel_level = state.latest_frame.fuel_level;
    let remaining = (total_laps as f32 - state.get_current_lap_fractional()).max(0.0);
    let progress = state.latest_frame.lap_dist_pct;
    div()
        .flex()
        .gap(px(8.0))
        .items_start()
        .child(cards::render_metric_card(
            "FUEL LEVEL",
            format!("{fuel_level:.2} L"),
            WHITE,
            Some((
                ui::fraction_of(fuel_level, fuel_capacity),
                format!("{fuel_level:.1}L / {fuel_capacity:.1}L"),
                FUEL_LEVEL_BAR_COLOR,
            )),
            FILL,
        ))
        .child(cards::render_metric_card(
            "LAPS REMAINING",
            laps_remaining_text(remaining, total_laps, state.laps_down),
            WHITE,
            Some((
                progress,
                format!("Lap {:.0}%", progress * 100.0),
                LAP_PROGRESS_BAR_COLOR,
            )),
            FILL,
        ))
        .child(cards::render_fuel_to_add_card(
            state.latest_frame.pit_sv_fuel,
            fuel_level,
            fuel_capacity,
            rates,
            FILL,
        ))
}

/// The four strategy cards. They have their own row, because with the status cards they are wider
/// than the default window.
fn render_strategy_cards(outcomes: [Option<&StrategyOutcome>; 4], extra_liters: f32) -> Div {
    let [low, avg, push, max] = outcomes;
    div().flex().gap(px(8.0)).children(
        [
            ("LAPS LEFT (AVG)", avg, AVG_COLOR, CAUTION_TEXT_COLOR),
            ("LAPS LEFT (PUSH)", push, PUSH_COLOR, PUSH_TEXT_COLOR),
            ("LAPS LEFT (LOW)", low, LOW_COLOR, LOW_TEXT_COLOR),
            ("LAPS LEFT (MAX)", max, MAX_COLOR, MAX_TEXT_COLOR),
        ]
        .into_iter()
        .map(|(label, outcome, color, pit_color)| {
            ui::frame(FILL.card_background(), Some((2.0, color)), 16.0)
                .rounded(px(8.0))
                .child(cards::render_laps_left_card(
                    label,
                    outcome,
                    color,
                    pit_color,
                    LAPS_LEFT_SIZE_TAB,
                    extra_liters,
                ))
        }),
    )
}

fn render_fuel_rates(rates: &crate::strategy::Rates, total_laps: i32) -> Div {
    let rate_text = |rate: Option<f32>| rate.map_or("N/A".to_string(), |v| format!("{v:.3}L"));
    let avg_lap_count = ((total_laps as f32 * 0.10).ceil() as usize).max(5);
    let short_lap_count = ((total_laps as f32 * 0.05).ceil() as usize).max(3);
    div()
        .flex()
        .gap(px(16.0))
        .child(text("Fuel/Lap:", 14.0, GRAY))
        .child(num(
            format!("LOW: {} ({short_lap_count} laps)", rate_text(rates.low)),
            14.0,
            LOW_COLOR,
        ))
        .child(num(
            format!("AVG: {} ({avg_lap_count} laps)", rate_text(rates.avg)),
            14.0,
            AVG_COLOR,
        ))
        .child(num(
            format!("PUSH: {} ({short_lap_count} laps)", rate_text(rates.push)),
            14.0,
            PUSH_COLOR,
        ))
        .child(num(
            format!("MAX: {} (1 lap)", rate_text(rates.max)),
            14.0,
            MAX_COLOR,
        ))
}

fn render_laps_down_warning(laps_down: i32, laps_to_go: f32) -> Div {
    ui::frame(WARNING_BACKGROUND_COLOR, Some((2.0, RED)), 12.0)
        .rounded(px(8.0))
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(text("⚠", 24.0, RED))
        .child(
            num(
                format!("DOWN {laps_down} LAP(S) - Race ends when LEADER finishes! ({laps_to_go:.0} laps to go)"),
                16.0,
                WARNING_TEXT_LIGHT_COLOR,
            )
            .font_weight(FontWeight::BOLD),
        )
}

fn render_fuel_chart(state: &AppState, rates: &crate::strategy::Rates, total_laps: i32) -> Div {
    let filtered = state.get_filtered_fuel_data();
    let frame = ui::frame(
        CHART_BACKGROUND_COLOR,
        Some((1.0, CHART_STROKE_COLOR)),
        12.0,
    )
    .rounded(px(8.0));
    if filtered.is_empty() {
        return frame.child(plot::empty_chart(
            CHART_HEIGHT,
            "⏳ Waiting for lap data...",
        ));
    }

    let (min_lap, max_lap) = (
        state.lap_data.first().map_or(1, |l| l.lap_number),
        state.lap_data.last().map_or(1, |l| l.lap_number),
    );
    // One point for each lap, so that the tooltip shows the rate on all laps.
    let flat = |rate: f32| -> Vec<(f64, f64)> {
        (min_lap..=max_lap)
            .map(|lap| (lap as f64, rate as f64))
            .collect()
    };
    let mut series = vec![
        Series::new(
            "Fuel/Lap",
            filtered
                .iter()
                .map(|(lap, fuel)| (*lap as f64, *fuel as f64))
                .collect(),
            GRAY,
        )
        .width(2.0),
    ];
    for (name, rate, color) in [
        ("LOW", rates.low, LOW_COLOR),
        ("AVG", rates.avg, AVG_COLOR),
        ("PUSH", rates.push, PUSH_COLOR),
        ("MAX", rates.max, MAX_COLOR),
    ] {
        if let Some(rate) = rate {
            series.push(
                Series::new(name, flat(rate), color)
                    .legend(format!("{name} {rate:.3}L"))
                    .width(2.5)
                    .dashed(),
            );
        }
    }

    // The chart does not mark the AVG laps, because there are too many of them.
    let (_avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(total_laps);
    let marker = |lap: &i32, color: Color| Marker {
        x: *lap as f64,
        color,
        width: 3.0,
    };
    let markers = push_laps
        .iter()
        .map(|lap| marker(lap, PLOT_DARK_PUSH_COLOR))
        .chain(low_laps.iter().map(|lap| marker(lap, PLOT_DARK_LOW_COLOR)))
        .chain(
            state
                .get_pit_stop_laps()
                .iter()
                .map(|lap| marker(lap, PIT_COLOR)),
        )
        .collect();

    frame
        .child(ui::heading("📈 FUEL USAGE PER LAP", 16.0, HEADER_TEXT_COLOR).mb(px(4.0)))
        .child(
            LapChart {
                id: "fuel-per-lap".into(),
                series,
                markers,
                x_label: None,
                y_label: None,
            }
            .render(CHART_HEIGHT),
        )
}

fn render_timeline_panel(
    state: &AppState,
    analysis: &crate::strategy::StrategyAnalysis,
    outcomes: [Option<&StrategyOutcome>; 4],
    sim_results: Option<&[SimulationResult; 4]>,
    fuel_capacity: f32,
    extra_liters: f32,
) -> Option<Div> {
    let total_laps = state.get_effective_total_laps();
    let has_avg = outcomes[1].is_some();
    if state.current_lap <= 0 || !has_avg || total_laps <= 0 {
        return None;
    }
    let current_fuel = state.latest_frame.fuel_level;
    let current_lap = state.get_current_lap_fractional();
    let simulate = |rate: f32| {
        checking_fuel::simulate_race_strategy(
            current_fuel,
            current_lap,
            total_laps,
            rate,
            fuel_capacity,
        )
    };

    // One row for each fuel rate, and the calculated budget row. All values come from the outcomes,
    // so that the chart agrees with the cards above it.
    let mut rows: Vec<StintRow> = [
        ("LOW", LOW_COLOR),
        ("AVG", AVG_COLOR),
        ("PUSH", PUSH_COLOR),
        ("MAX", MAX_COLOR),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(i, (name, color))| {
        let o = outcomes[i]?;
        // The cached simulation of the frame is for the same four rates.
        let sim = sim_results.map_or_else(|| simulate(o.fuel_per_lap), |cached| cached[i].clone());
        let window =
            crate::strategy::compute_pit_window(state, o.fuel_per_lap, fuel_capacity, extra_liters)
                .map(|w| (w.earliest_lap, w.latest_lap));
        Some(StintRow {
            label: name.to_string(),
            fuel_per_lap: o.fuel_per_lap,
            color,
            pit_laps: sim.pit_details.iter().map(|(lap, _)| *lap).collect(),
            stops: sim.num_stops,
            can_finish: sim.can_finish,
            window,
            is_budget: false,
        })
    })
    .collect();

    // The budget row: the highest fuel rate that keeps the reference stop count. All pace between
    // AVG and this rate costs no extra stop.
    if let Some(budget) = analysis.max_sustainable.as_ref() {
        let sim = simulate(budget.fuel_per_lap);
        rows.push(StintRow {
            // The name shows what the value is: a real limit, or the highest rate that a driver can
            // hold when the real limit is too high.
            label: if budget.unconstrained {
                "MAX SAFE"
            } else {
                "BUDGET"
            }
            .to_string(),
            fuel_per_lap: budget.fuel_per_lap,
            color: CAUTION_TEXT_LIGHT_COLOR,
            pit_laps: sim.pit_details.iter().map(|(lap, _)| *lap).collect(),
            stops: sim.num_stops,
            can_finish: sim.can_finish,
            window: None,
            is_budget: true,
        });
    }

    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(ui::heading(
                format!("STINT TIMELINE ({fuel_capacity:.1}L tank)"),
                16.0,
                HEADER_TEXT_COLOR,
            ))
            .child(
                div().w_full().h(px(TIMELINE_HEIGHT)).child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            paint_stint_timeline(
                                &mut Painter::new(window, cx),
                                edges(bounds),
                                &rows,
                                total_laps,
                                current_lap,
                            )
                        },
                    )
                    .size_full(),
                ),
            ),
    )
}

const TIMELINE_LABEL_W: f32 = 96.0;
const TIMELINE_TRAILER_W: f32 = 86.0;
const TIMELINE_ROW_H: f32 = 26.0;
const TIMELINE_BAR_H: f32 = 16.0;
const TIMELINE_AXIS_H: f32 = 18.0;
/// Four rates (LOW, AVG, PUSH, MAX) and the budget row. The height uses this constant and not the
/// number of rows, so that the chart does not grow by one row at a time when data arrives.
const TIMELINE_MAX_ROWS: usize = 5;
const TIMELINE_HEIGHT: f32 = TIMELINE_MAX_ROWS as f32 * TIMELINE_ROW_H + TIMELINE_AXIS_H;

/// Stint timeline: the pit laps for each fuel strategy on a shared lap axis.
///
/// The driver usually wants to know how much more pace is possible before it costs a stop. On a
/// shared lap axis, the answer is the row where the number of segments changes.
fn paint_stint_timeline(
    painter: &mut Painter,
    (left, top, right, _bottom): (f32, f32, f32, f32),
    rows: &[StintRow],
    total_laps: i32,
    current_lap: f32,
) {
    let full_w = (right - left).min(TIMELINE_WIDTH);
    let track_x0 = left + TIMELINE_LABEL_W;
    let track_w = (full_w - TIMELINE_LABEL_W - TIMELINE_TRAILER_W).max(10.0);
    let lap_x = |lap: f32| track_x0 + track_w * (lap / total_laps as f32).clamp(0.0, 1.0);
    let dim = Color::rgb(120, 120, 135);

    for (i, row) in rows.iter().enumerate() {
        let y = top + i as f32 * TIMELINE_ROW_H;
        let mid = y + TIMELINE_ROW_H * 0.5;
        painter.text(
            pt(left, mid),
            Anchor::LeftCenter,
            row.label.clone(),
            11.0,
            row.color,
        );
        painter.text(
            pt(left + TIMELINE_LABEL_W - 8.0, mid),
            Anchor::RightCenter,
            format!("{:.3}", row.fuel_per_lap),
            11.0,
            dim,
        );

        let bar_top = mid - TIMELINE_BAR_H * 0.5;
        // The pit window, shaded behind the stints: the range in which the first stop can move if
        // there is a caution.
        if let Some((from, to)) = row.window {
            let (x0, x1) = (lap_x(from as f32), lap_x(to as f32));
            if x1 - x0 >= 1.0 {
                painter.rect_filled(
                    rect(x0, y + 1.0, x1, y + TIMELINE_ROW_H - 1.0),
                    2.0,
                    row.color.faded(0.18),
                );
            }
        }

        if !row.can_finish {
            painter.rect_filled(
                rect(
                    track_x0,
                    bar_top,
                    track_x0 + track_w,
                    bar_top + TIMELINE_BAR_H,
                ),
                3.0,
                WARNING_BACKGROUND_COLOR,
            );
            painter.text(
                pt(track_x0 + track_w * 0.5, mid),
                Anchor::CenterCenter,
                "CANNOT FINISH",
                11.0,
                WARNING_TEXT_LIGHT_COLOR,
            );
        } else {
            let edges = stint_edges(current_lap, &row.pit_laps, total_laps);
            for pair in edges.windows(2) {
                // A gap of 1 px at each pit lap shows the stints as separate segments.
                let (x0, x1) = (lap_x(pair[0]) + 1.0, lap_x(pair[1]) - 1.0);
                if x1 <= x0 {
                    continue;
                }
                let fill = row.color.faded(if row.is_budget { 0.35 } else { 0.75 });
                painter.rect_filled(rect(x0, bar_top, x1, bar_top + TIMELINE_BAR_H), 3.0, fill);
                if x1 - x0 > 34.0 {
                    painter.text(
                        pt((x0 + x1) / 2.0, mid),
                        Anchor::CenterCenter,
                        format!("{:.0}", pair[1] - pair[0]),
                        11.0,
                        Color::rgb(20, 20, 25),
                    );
                }
            }
            for lap in &row.pit_laps {
                let x = lap_x(*lap as f32);
                painter.line(
                    pt(x, bar_top - 3.0),
                    pt(x, bar_top + TIMELINE_BAR_H + 3.0),
                    2.0,
                    CAUTION_BORDER_COLOR,
                );
            }
        }

        painter.text(
            pt(track_x0 + track_w + 8.0, mid),
            Anchor::LeftCenter,
            stops_text(row.can_finish, row.stops),
            11.0,
            row.color,
        );
    }

    // The axis position uses the fixed row count, so that it does not move when strategies show
    // or do not show.
    let axis_y = top + TIMELINE_MAX_ROWS as f32 * TIMELINE_ROW_H + 2.0;
    painter.line(
        pt(track_x0, axis_y),
        pt(track_x0 + track_w, axis_y),
        1.0,
        CHART_STROKE_COLOR,
    );
    let step = lap_tick_step(total_laps) as usize;
    for lap in (0..=total_laps.max(0)).step_by(step.max(1)) {
        let x = lap_x(lap as f32);
        painter.line(pt(x, axis_y), pt(x, axis_y + 3.0), 1.0, CHART_STROKE_COLOR);
        painter.text(
            pt(x, axis_y + 5.0),
            Anchor::CenterTop,
            lap.to_string(),
            9.0,
            dim,
        );
    }
    let cx = lap_x(current_lap);
    painter.line(pt(cx, top), pt(cx, axis_y), 1.0, SUCCESS_BORDER_COLOR);
}

fn render_lap_table(state: &AppState, total_laps: i32) -> Div {
    let panel = div().w(px(400.0)).flex().flex_col().gap(px(4.0));
    if state.lap_data.is_empty() {
        return panel;
    }
    let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(total_laps);
    let is_used =
        |lap: i32| avg_laps.contains(&lap) || push_laps.contains(&lap) || low_laps.contains(&lap);
    let mut laps: Vec<_> = state
        .lap_data
        .iter()
        .filter(|lap| is_used(lap.lap_number))
        .collect();
    let skip = laps.len().saturating_sub(LAP_TABLE_ROWS);
    laps.drain(..skip);

    let row = |cells: [Div; 4]| {
        let [a, b, c, d] = cells;
        div()
            .flex()
            .h(px(20.0))
            .child(a.w(px(60.0)))
            .child(b.w(px(80.0)))
            .child(c.w(px(80.0)))
            .child(d.flex_1())
    };
    let header = row(["Lap", "Fuel (L)", "Flags", "Use"].map(|h| ui::heading(h, 14.0, WHITE)));
    let body = laps.into_iter().enumerate().map(|(i, lap)| {
        let is_avg = avg_laps.contains(&lap.lap_number);
        let is_push = push_laps.contains(&lap.lap_number);
        let is_low = low_laps.contains(&lap.lap_number);
        let color = if is_push {
            PUSH_COLOR
        } else if is_avg {
            AVG_COLOR
        } else if is_low {
            LOW_COLOR
        } else {
            WHITE
        };
        let flag = if lap.green_flag_count > lap.yellow_flag_count {
            "Green"
        } else {
            "Yellow"
        };
        row([
            num(lap.lap_number.to_string(), 14.0, color),
            num(format!("{:.3}", lap.fuel_used), 14.0, color),
            text(flag, 14.0, color),
            text(use_marker(is_avg, is_push, is_low), 14.0, color),
        ])
        .when(i % 2 == 1, |r| r.bg(Color::gray(255).faded(0.04)))
    });

    panel
        .child(ui::heading(
            format!("📋 RECENT FUEL USAGE (Last {LAP_TABLE_ROWS} Strategy Laps)"),
            16.0,
            HEADER_TEXT_COLOR,
        ))
        .child(header)
        .children(body)
}

use gpui::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn stops_text_covers_each_count() {
        assert_eq!(stops_text(false, 2), "—");
        assert_eq!(stops_text(true, 0), "NO STOP");
        assert_eq!(stops_text(true, 1), "1 STOP");
        assert_eq!(stops_text(true, 3), "3 STOPS");
    }

    #[test]
    fn lap_tick_step_gives_round_steps() {
        assert_eq!(lap_tick_step(8), 1);
        assert_eq!(lap_tick_step(30), 5);
        assert_eq!(lap_tick_step(100), 20);
        assert_eq!(lap_tick_step(200), 25);
        assert_eq!(lap_tick_step(2000), 250);
    }

    #[test]
    fn stint_edges_go_from_now_to_the_flag() {
        assert_eq!(stint_edges(3.5, &[10, 20], 30), vec![3.5, 10.0, 20.0, 30.0]);
        assert_eq!(stint_edges(3.5, &[], 30), vec![3.5, 30.0]);
    }

    #[test]
    fn use_marker_names_the_strategies() {
        assert_eq!(use_marker(true, true, false), "AVG+PUSH");
        assert_eq!(use_marker(true, false, true), "AVG+LOW");
        assert_eq!(use_marker(false, false, true), "LOW");
        assert_eq!(use_marker(false, false, false), "");
    }

    proptest! {
        #[test]
        fn lap_tick_step_gives_at_most_nine_ticks_up_to_800_laps(total in 1i32..800) {
            let step = lap_tick_step(total);
            prop_assert!(step >= 1);
            prop_assert!(total / step <= 8, "{total} / {step}");
        }
    }
}
