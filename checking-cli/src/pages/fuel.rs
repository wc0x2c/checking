//! The Fuel page: the fuel use of each strategy, the fuel use chart, the stint timeline and
//! the lap table.
//!
//! The fuel and pit values come from `strategy::analyze`, which the overlays also use, and from
//! `pit_now::PitNow`. Read the values from there, and do not calculate them again here.
//!
//! Each section keeps its space when it has no data. Thus, when telemetry arrives during a race, the
//! text on the page changes but nothing moves.

use checking_fuel::AppState;
use gpui::{
    Div, FontWeight, IntoElement, ParentElement, Styled, canvas, div, prelude::FluentBuilder as _,
    px,
};

use crate::pit_now::{PitNow, StopNeed};
use crate::strategy::StrategyOutcome;
use crate::ui::paint::{Anchor, Painter, edges, pt, rect};
use crate::ui::plot::{self, LapChart, Marker, Series};
use crate::ui::{
    self, AVG_COLOR, Color, GRAY, HEADER_TEXT_COLOR, LOW_COLOR, MAX_COLOR, PIT_COLOR, PUSH_COLOR,
    RED, WARNING_TEXT_COLOR, WHITE, num, text,
};

const WARNING_BACKGROUND_COLOR: Color = Color::rgb(80, 20, 20);
const CHART_BACKGROUND_COLOR: Color = Color::rgb(25, 25, 30);
const CHART_STROKE_COLOR: Color = Color::rgb(60, 60, 70);
const WARNING_TEXT_LIGHT_COLOR: Color = Color::rgb(255, 200, 200);
const CAUTION_TEXT_LIGHT_COLOR: Color = Color::rgb(255, 220, 120);
const SUCCESS_BORDER_COLOR: Color = Color::rgb(100, 255, 120);
const CAUTION_BORDER_COLOR: Color = Color::rgb(255, 200, 50);
const PIT_NOW_COLOR: Color = Color::rgb(190, 130, 255);
const PLOT_DARK_PUSH_COLOR: Color = Color::rgb(80, 25, 25);
const PLOT_DARK_LOW_COLOR: Color = Color::rgb(30, 80, 35);

/// The lapped driver warning. The space is kept also when the car is on the lead lap.
const LAPS_DOWN_WARNING_HEIGHT: f32 = 58.0;

/// The fuel use chart. Its "waiting for lap data" placeholder has the same height.
const CHART_HEIGHT: f32 = 280.0;

/// The minimum height of the bottom row of panels (stint timeline and lap table). The lap table can
/// be taller.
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

/// Keeps the PIT NOW plan steady during a lap.
///
/// The fuel use is not even in a lap. Without this hold, a plan near a limit changes between two
/// results many times in each lap.
#[derive(Default)]
pub struct PitNowHold {
    last: Option<PitNow>,
}

impl PitNowHold {
    /// Returns the plan to show. During a lap, the need only gets worse, and a wait that is not
    /// possible stays not possible. A new lap or a car on pit road takes the new plan with no
    /// change.
    fn update(&mut self, mut plan: PitNow, is_on_pit_road: bool) -> PitNow {
        // The first pit lap is the current lap.
        let last = self
            .last
            .take()
            .filter(|last| last.pit_laps == plan.pit_laps && !is_on_pit_road);
        if let Some(last) = last {
            plan.need = worse_need(last.need, plan.need);
            plan.wait_until_lap = last.wait_until_lap.and(plan.wait_until_lap);
        }
        self.last = Some(plan.clone());
        plan
    }
}

fn worse_need(a: StopNeed, b: StopNeed) -> StopNeed {
    match (a, b) {
        (StopNeed::OutOfReach, _) | (_, StopNeed::OutOfReach) => StopNeed::OutOfReach,
        (StopNeed::Needed, _) | (_, StopNeed::Needed) => StopNeed::Needed,
        (StopNeed::NotNeeded, StopNeed::NotNeeded) => StopNeed::NotNeeded,
    }
}

/// A fuel rate for the driver, rounded down to the 0.01 L that the PIT NOW text shows.
fn round_down_rate(rate: f32) -> f32 {
    (rate * 100.0).floor() / 100.0
}

/// The instructions for a stop at the end of the current lap, on one line.
///
/// The fuel is rounded up and the rates are rounded down, so that a driver who follows the text
/// does not run out of fuel.
pub fn pit_now_text(plan: &PitNow) -> String {
    let add = format!("add {:.1} L", (plan.fuel_to_add * 10.0).ceil() / 10.0);
    match plan.need {
        StopNeed::NotNeeded => return "PIT NOW: no stop needed".to_string(),
        StopNeed::OutOfReach => {
            return format!("PIT NOW: {add} | the fuel may not last to the end of this lap");
        }
        StopNeed::Needed => {}
    }
    let mut parts = vec![
        add,
        format!("burn up to {:.2} L/lap", round_down_rate(plan.burn_target)),
    ];
    if let Some(rate) = plan.save_target {
        parts.push(format!(
            "save to {:.2} L/lap for 1 less stop",
            round_down_rate(rate)
        ));
    }
    if let Some(lap) = plan.wait_until_lap {
        parts.push(format!("wait until L{lap} to save a stop"));
    }
    format!("PIT NOW: {}", parts.join(" | "))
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
        (true, true, true) => "AVG+PUSH+LOW",
        (true, true, false) => "AVG+PUSH",
        (true, false, true) => "AVG+LOW",
        (true, false, false) => "AVG",
        (false, true, true) => "PUSH+LOW",
        (false, true, false) => "PUSH",
        (false, false, true) => "LOW",
        (false, false, false) => "",
    }
}

pub fn render(
    state: &AppState,
    extra_liters: f32,
    fuel_tank_pct: Option<f32>,
    pit_now_hold: &mut PitNowHold,
) -> impl IntoElement {
    let total_laps = state.get_effective_total_laps();
    let fuel_capacity =
        checking_fuel::get_effective_fuel_capacity(state.get_fuel_capacity(), fuel_tank_pct);
    let analysis = crate::strategy::analyze(state, extra_liters, fuel_capacity);
    let rates = crate::strategy::Rates::from_state(state, total_laps);
    let pit_now = PitNow::new(state, &rates, fuel_capacity, extra_liters)
        .map(|plan| pit_now_hold.update(plan, state.latest_frame.on_pit_road == 1));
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
                .min_h(px(BOTTOM_PANEL_HEIGHT))
                .child(
                    div()
                        .w(px(TIMELINE_WIDTH))
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(render_timeline_panel(
                            state,
                            &analysis,
                            pit_now,
                            outcomes,
                            fuel_capacity,
                            extra_liters,
                        )),
                )
                .child(render_lap_table(state, total_laps)),
        )
}

fn render_fuel_rates(rates: &crate::strategy::Rates, total_laps: i32) -> Div {
    let rate_text = |rate: Option<f32>| rate.map_or("N/A".to_string(), |v| format!("{v:.3} L"));
    let avg_lap_count = ((total_laps as f32 * 0.10).ceil() as usize).max(5);
    let short_lap_count = ((total_laps as f32 * 0.05).ceil() as usize).max(3);
    div()
        .flex()
        .flex_wrap()
        .gap_x(px(16.0))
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
    let laps = if laps_down == 1 { "LAP" } else { "LAPS" };
    ui::frame(WARNING_BACKGROUND_COLOR, Some((2.0, RED)), 0.0)
        .px(px(12.0))
        .rounded(px(8.0))
        .size_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(text("⚠", 24.0, RED))
        .child(
            num(
                format!("DOWN {laps_down} {laps} - Your race ends when the LEADER finishes ({laps_to_go:.0} laps to go)"),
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
    .rounded(px(8.0))
    .child(
        div()
            .flex()
            .items_baseline()
            .justify_between()
            .mb(px(4.0))
            .child(ui::heading(
                "📈 FUEL USAGE PER LAP",
                16.0,
                HEADER_TEXT_COLOR,
            ))
            .child(text(
                "Vertical lines: yellow = pit stop, red = PUSH lap, green = LOW lap",
                12.0,
                GRAY,
            )),
    );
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
                    .legend(format!("{name} {rate:.3} L"))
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

    frame.child(
        LapChart {
            id: "fuel-per-lap".into(),
            series,
            markers,
            x_label: Some("Lap".into()),
            y_label: Some("L/lap".into()),
        }
        .render(CHART_HEIGHT),
    )
}

fn render_timeline_panel(
    state: &AppState,
    analysis: &crate::strategy::StrategyAnalysis,
    pit_now: Option<PitNow>,
    outcomes: [Option<&StrategyOutcome>; 4],
    fuel_capacity: f32,
    extra_liters: f32,
) -> Div {
    let total_laps = state.get_effective_total_laps();
    let has_avg = outcomes[1].is_some();
    if state.current_lap <= 0 || !has_avg || total_laps <= 0 {
        return div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(ui::heading("STINT TIMELINE", 16.0, HEADER_TEXT_COLOR))
            .child(text(
                "The pit stops of each strategy show here after some laps with a green flag.",
                14.0,
                GRAY,
            ));
    }
    let current_lap = state.get_current_lap_fractional();
    let simulate =
        |rate: f32| crate::strategy::simulate_plan(state, rate, fuel_capacity, extra_liters);

    // One row for each fuel rate, and the calculated budget row. All values come from the outcomes,
    // so that the chart agrees with the overlays.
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
        let sim = simulate(o.fuel_per_lap);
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

    if let Some(plan) = pit_now
        .as_ref()
        .filter(|plan| plan.need != StopNeed::NotNeeded)
    {
        rows.push(StintRow {
            label: "PIT NOW".to_string(),
            // The same value as in the text below the timeline.
            fuel_per_lap: round_down_rate(plan.burn_target),
            color: PIT_NOW_COLOR,
            pit_laps: plan.pit_laps.clone(),
            stops: plan.pit_laps.len() as i32,
            can_finish: true,
            window: None,
            is_budget: false,
        });
    }

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(ui::heading(
            format!("STINT TIMELINE ({fuel_capacity:.1} L tank)"),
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
        )
        .child(ui::reserved_row(
            PIT_NOW_TEXT_HEIGHT,
            pit_now.map(|plan| {
                // The caution color shows that a later stop is better.
                let color = match (plan.need, plan.wait_until_lap) {
                    (StopNeed::OutOfReach, _) => WARNING_TEXT_COLOR,
                    (StopNeed::Needed, Some(_)) => CAUTION_TEXT_LIGHT_COLOR,
                    (StopNeed::Needed, None) | (StopNeed::NotNeeded, _) => PIT_NOW_COLOR,
                };
                num(pit_now_text(&plan), PIT_NOW_TEXT_SIZE, color)
                    .line_height(px(PIT_NOW_TEXT_HEIGHT / 2.0))
                    .w_full()
            }),
        ))
}

const TIMELINE_LABEL_W: f32 = 112.0;
const TIMELINE_TRAILER_W: f32 = 86.0;
const TIMELINE_ROW_H: f32 = 26.0;
const TIMELINE_BAR_H: f32 = 16.0;
const TIMELINE_AXIS_H: f32 = 18.0;
/// Four rates (LOW, AVG, PUSH, MAX), the budget row and the PIT NOW row. The height uses this
/// constant and not the number of rows, so that the chart does not grow by one row at a time when
/// data arrives.
const TIMELINE_MAX_ROWS: usize = 6;
const TIMELINE_HEIGHT: f32 = TIMELINE_MAX_ROWS as f32 * TIMELINE_ROW_H + TIMELINE_AXIS_H;

/// The PIT NOW instructions below the timeline. The space is for two lines, because the text wraps
/// when the window is narrow.
const PIT_NOW_TEXT_HEIGHT: f32 = 32.0;
/// The longest instructions fit on one line in `TIMELINE_WIDTH` at this size.
const PIT_NOW_TEXT_SIZE: f32 = 11.0;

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
            format!("{:.3} L", row.fuel_per_lap),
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
    painter.text(
        pt(track_x0 - 8.0, axis_y + 5.0),
        Anchor::RightTop,
        "Lap",
        9.0,
        dim,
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
    let panel = div()
        .w(px(400.0))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(ui::heading(
            format!("📋 RECENT FUEL USAGE (last {LAP_TABLE_ROWS} strategy laps)"),
            16.0,
            HEADER_TEXT_COLOR,
        ));
    let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(total_laps);
    let is_used =
        |lap: i32| avg_laps.contains(&lap) || push_laps.contains(&lap) || low_laps.contains(&lap);
    let mut laps: Vec<_> = state
        .lap_data
        .iter()
        .filter(|lap| is_used(lap.lap_number))
        .collect();
    if laps.is_empty() {
        return panel.child(text("No strategy laps yet.", 14.0, GRAY));
    }
    // The newest lap is first, so that it shows when the window is small.
    laps.reverse();
    laps.truncate(LAP_TABLE_ROWS);

    let row = |cells: [Div; 4]| {
        let [a, b, c, d] = cells;
        div()
            .flex()
            .items_center()
            .h(px(22.0))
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

    panel.child(header).children(body)
}

#[cfg(test)]
mod tests {
    use bolero::check;

    use super::*;

    #[test]
    fn stops_text_covers_each_count() {
        assert_eq!(stops_text(false, 2), "—");
        assert_eq!(stops_text(true, 0), "NO STOP");
        assert_eq!(stops_text(true, 1), "1 STOP");
        assert_eq!(stops_text(true, 3), "3 STOPS");
    }

    fn pit_now(save_target: Option<f32>, wait_until_lap: Option<i32>) -> PitNow {
        PitNow {
            pit_laps: vec![12, 30],
            need: StopNeed::Needed,
            fuel_to_add: 34.42,
            burn_target: 2.719,
            save_target,
            wait_until_lap,
        }
    }

    #[test]
    fn pit_now_text_shows_only_the_available_parts() {
        assert_eq!(
            pit_now_text(&pit_now(None, None)),
            "PIT NOW: add 34.5 L | burn up to 2.71 L/lap"
        );
        assert_eq!(
            pit_now_text(&pit_now(Some(2.419), None)),
            "PIT NOW: add 34.5 L | burn up to 2.71 L/lap | save to 2.41 L/lap for 1 less stop"
        );
        assert_eq!(
            pit_now_text(&pit_now(None, Some(17))),
            "PIT NOW: add 34.5 L | burn up to 2.71 L/lap | wait until L17 to save a stop"
        );
        assert_eq!(
            pit_now_text(&pit_now(Some(2.419), Some(17))),
            "PIT NOW: add 34.5 L | burn up to 2.71 L/lap | save to 2.41 L/lap for 1 less stop \
             | wait until L17 to save a stop"
        );
    }

    #[test]
    fn pit_now_text_follows_the_need() {
        for (need, text) in [
            (StopNeed::NotNeeded, "PIT NOW: no stop needed"),
            (
                StopNeed::OutOfReach,
                "PIT NOW: add 34.5 L | the fuel may not last to the end of this lap",
            ),
        ] {
            let plan = PitNow {
                need,
                ..pit_now(None, None)
            };
            assert_eq!(pit_now_text(&plan), text);
        }
    }

    #[test]
    fn held_plan_only_gets_worse_during_a_lap() {
        let plan = |need, wait_until_lap| PitNow {
            need,
            ..pit_now(None, wait_until_lap)
        };
        let mut hold = PitNowHold::default();
        for (new, shown) in [
            (
                plan(StopNeed::NotNeeded, Some(17)),
                plan(StopNeed::NotNeeded, Some(17)),
            ),
            (plan(StopNeed::Needed, None), plan(StopNeed::Needed, None)),
            (
                plan(StopNeed::NotNeeded, Some(17)),
                plan(StopNeed::Needed, None),
            ),
        ] {
            assert_eq!(hold.update(new, false), shown);
        }

        // The amounts are not held.
        let less_fuel = PitNow {
            fuel_to_add: 20.0,
            ..plan(StopNeed::Needed, None)
        };
        assert_eq!(hold.update(less_fuel.clone(), false), less_fuel);
    }

    #[test]
    fn a_new_lap_or_a_stop_releases_the_held_plan() {
        let good = PitNow {
            need: StopNeed::NotNeeded,
            ..pit_now(None, Some(17))
        };
        let next_lap = PitNow {
            pit_laps: vec![13, 30],
            ..good.clone()
        };
        for (plan, is_on_pit_road) in [(next_lap, false), (good, true)] {
            let mut hold = PitNowHold::default();
            hold.update(pit_now(None, None), false);
            assert_eq!(hold.update(plan.clone(), is_on_pit_road), plan);
        }
    }

    #[test]
    fn longest_pit_now_text_fits_in_the_timeline() {
        // A monospace character is approximately 0.6 times as wide as the font size.
        const CHAR_WIDTH: f32 = 0.6 * PIT_NOW_TEXT_SIZE;
        let plan = PitNow {
            pit_laps: vec![100, 150],
            need: StopNeed::Needed,
            fuel_to_add: 104.5,
            burn_target: 12.71,
            save_target: Some(12.41),
            wait_until_lap: Some(117),
        };
        let width = pit_now_text(&plan).chars().count() as f32 * CHAR_WIDTH;
        assert!(width <= TIMELINE_WIDTH, "width = {width}");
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
        // The first lap is the only lap of all strategies.
        assert_eq!(use_marker(true, true, true), "AVG+PUSH+LOW");
        assert_eq!(use_marker(false, true, true), "PUSH+LOW");
        assert_eq!(use_marker(true, true, false), "AVG+PUSH");
        assert_eq!(use_marker(true, false, true), "AVG+LOW");
        assert_eq!(use_marker(false, false, true), "LOW");
        assert_eq!(use_marker(false, false, false), "");
    }

    #[test]
    fn lap_tick_step_gives_at_most_nine_ticks_up_to_800_laps() {
        check!()
            .with_generator(1i32..800)
            .cloned()
            .for_each(|total| {
                let step = lap_tick_step(total);
                assert!(step >= 1);
                assert!(total / step <= 8, "{total} / {step}");
            });
    }
}
