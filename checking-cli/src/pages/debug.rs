//! The Debug page: the fuel capacity values and the fuel estimates of each lap.

use checking_fuel::AppState;
use gpui::{Div, IntoElement, ParentElement, Styled, div, px};

use crate::ui::plot::{LapChart, Marker, Series};
use crate::ui::{
    self, AVG_COLOR, Color, GRAY, GREEN, LIGHT_BLUE, LIGHT_GRAY, LOW_COLOR, MAX_COLOR, PUSH_COLOR,
    RED, WHITE, YELLOW, heading, num, text,
};

/// Width of the caption column in the current frame grid. It fits the longest caption, so that the
/// values align.
const DEBUG_LABEL_COL_WIDTH: f32 = 260.0;

const CHART_HEIGHT: f32 = 250.0;

/// Number of laps in the fuel capacity table.
const CAPACITY_TABLE_ROWS: usize = 50;

const USED_CAPACITY_COLOR: Color = Color::rgb(255, 150, 255);

/// The tank capacity that the fuel level and its percentage give. 0 when the percentage is too
/// small to divide by.
pub fn calculated_capacity(fuel_level: f32, fuel_level_pct: f32) -> f32 {
    if fuel_level_pct > 0.001 {
        fuel_level / fuel_level_pct
    } else {
        0.0
    }
}

pub fn render(state: &AppState) -> impl IntoElement {
    let page = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(heading("Debug: Fuel Estimates Over Time", 24.0, WHITE))
        .child(render_fuel_capacity_debug(state))
        .child(div().h(px(1.0)).w_full().bg(Color::gray(60)));

    if state.lap_snapshots.is_empty() {
        return page.child(text(
            "The fuel estimate charts show after the first complete lap.",
            16.0,
            GRAY,
        ));
    }

    let snapshots = &state.lap_snapshots;
    let points = |value: fn(&checking_fuel::LapSnapshot) -> Option<f32>| -> Vec<(f64, f64)> {
        snapshots
            .iter()
            .filter_map(|s| value(s).map(|v| (s.lap_number as f64, v as f64)))
            .collect()
    };
    let yellow_markers: Vec<Marker> = snapshots
        .iter()
        .filter(|s| s.was_yellow_lap)
        .map(|s| Marker {
            x: s.lap_number as f64,
            color: YELLOW,
            width: 2.0,
        })
        .collect();

    let estimates = LapChart {
        id: "fuel-estimates".into(),
        series: vec![
            Series::new("Actual", points(|s| s.fuel_used), GRAY).width(2.0),
            Series::new("LOW", points(|s| s.low_estimate), LOW_COLOR),
            Series::new("AVG", points(|s| s.avg_estimate), AVG_COLOR),
            Series::new("PUSH", points(|s| s.push_estimate), PUSH_COLOR),
            Series::new("MAX", points(|s| s.max_estimate), MAX_COLOR),
        ],
        markers: yellow_markers.clone(),
        x_label: Some("Lap".into()),
        y_label: Some("L/Lap".into()),
    };
    let fuel_level = LapChart {
        id: "fuel-level".into(),
        series: vec![Series::new(
            "Fuel Level",
            points(|s| Some(s.fuel_level_at_start)),
            Color::rgb(100, 200, 100),
        )],
        markers: yellow_markers,
        x_label: Some("Lap".into()),
        y_label: Some("Liters".into()),
    };
    let yellow_count = snapshots.iter().filter(|s| s.was_yellow_lap).count();

    page.child(heading(
        format!("Fuel Per Lap Estimates ({} laps)", snapshots.len()),
        18.0,
        WHITE,
    ))
    .child(estimates.render(CHART_HEIGHT))
    .child(heading("Fuel Level at Lap Start", 18.0, WHITE))
    .child(fuel_level.render(CHART_HEIGHT))
    .child(
        div()
            .flex()
            .gap(px(16.0))
            .child(text(
                format!("Total laps recorded: {}", snapshots.len()),
                14.0,
                LIGHT_GRAY,
            ))
            .children(
                (yellow_count > 0)
                    .then(|| text(format!("Yellow flag laps: {yellow_count}"), 14.0, YELLOW)),
            ),
    )
}

fn caption_row(label: &str, value: Div) -> Div {
    div()
        .flex()
        .gap(px(20.0))
        .child(
            div()
                .w(px(DEBUG_LABEL_COL_WIDTH))
                .child(text(label.to_string(), 14.0, LIGHT_GRAY)),
        )
        .child(value)
}

fn render_fuel_capacity_debug(state: &AppState) -> Div {
    let frame = &state.latest_frame;
    let calculated = calculated_capacity(frame.fuel_level, frame.fuel_level_pct);
    let diff = (frame.fuel_max_ltr - calculated).abs();

    let current = ui::frame(Color::rgb(30, 35, 40), None, 12.0)
        .rounded(px(4.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(heading("Current Frame Values:", 14.0, WHITE))
        .child(caption_row("FuelLevel (L):", num(format!("{:.3}", frame.fuel_level), 14.0, WHITE)))
        .child(caption_row("FuelLevelPct (raw):", num(format!("{:.6}", frame.fuel_level_pct), 14.0, WHITE)))
        .child(caption_row(
            "FuelLevelPct (%):",
            num(format!("{:.2}%", frame.fuel_level_pct * 100.0), 14.0, LIGHT_BLUE),
        ))
        .child(caption_row(
            "Max fuel (SDK tank x league limit):",
            num(format!("{:.3} L", frame.fuel_max_ltr), 14.0, YELLOW),
        ))
        .child(caption_row("Calculated Capacity:", num(format!("{calculated:.3} L"), 14.0, GREEN)))
        .child(caption_row(
            "Used Capacity (fuel_capacity):",
            num(format!("{:.3} L", frame.fuel_capacity), 14.0, USED_CAPACITY_COLOR),
        ))
        .children((diff > 1.0 && calculated > 0.0).then(|| {
            caption_row(
                "WARNING:",
                text(
                    format!(
                        "Max fuel ({:.1} L) and calculated capacity ({calculated:.1} L) differ by {diff:.1} L. The league possibly limits the fuel.",
                        frame.fuel_max_ltr
                    ),
                    14.0,
                    RED,
                ),
            )
        }));

    let section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(heading(
            "Fuel Capacity Debug (for partial fuel leagues)",
            18.0,
            WHITE,
        ))
        .child(current);
    if state.lap_snapshots.is_empty() {
        return section;
    }

    let row = |cells: [Div; 5]| {
        let [a, b, c, d, e] = cells;
        div()
            .flex()
            .gap(px(15.0))
            .child(a.w(px(50.0)))
            .child(b.w(px(110.0)))
            .child(c.w(px(110.0)))
            .child(d.w(px(110.0)))
            .child(e.w(px(110.0)))
    };
    let header = row([
        "Lap",
        "FuelLevelPct",
        "SDK Max (L)",
        "Calculated (L)",
        "Used (L)",
    ]
    .map(|h| heading(h, 14.0, WHITE)));
    let rows = state
        .lap_snapshots
        .iter()
        .rev()
        .take(CAPACITY_TABLE_ROWS)
        .map(|snap| {
            // The percentage in a snapshot is from the end of the lap.
            let fuel_level_at_end = snap.fuel_level_at_start - snap.fuel_used.unwrap_or_default();
            row([
                num(snap.lap_number.to_string(), 14.0, WHITE),
                num(format!("{:.4}", snap.fuel_level_pct), 14.0, WHITE),
                num(format!("{:.1}", snap.fuel_max_ltr), 14.0, YELLOW),
                num(
                    format!(
                        "{:.1}",
                        calculated_capacity(fuel_level_at_end, snap.fuel_level_pct)
                    ),
                    14.0,
                    GREEN,
                ),
                num(
                    format!("{:.1}", snap.fuel_capacity_calculated),
                    14.0,
                    USED_CAPACITY_COLOR,
                ),
            ])
        });

    section
        .child(heading("Fuel Capacity Per Lap:", 14.0, WHITE))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(header)
                .children(rows),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculated_capacity_divides_by_the_percentage() {
        assert_eq!(calculated_capacity(30.0, 0.5), 60.0);
    }

    #[test]
    fn calculated_capacity_of_an_empty_percentage_is_zero() {
        assert_eq!(calculated_capacity(30.0, 0.0), 0.0);
        assert_eq!(calculated_capacity(30.0, 0.0005), 0.0);
    }
}
