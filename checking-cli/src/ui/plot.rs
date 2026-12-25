//! A line chart with a lap axis: data lines, flat reference lines and vertical markers.
//!
//! It replaces `egui_plot`. The fuel charts do not need zoom or pan, so the chart fits the axes to
//! the data in each frame.

use gpui::{Div, IntoElement, ParentElement, Styled, canvas, div, px};

use super::paint::{Anchor, Painter, edges, pt};
use super::{Color, GRAY};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStyle {
    Solid,
    Dashed,
}

/// One line of the chart. A series with a name shows in the legend.
#[derive(Clone, Debug)]
pub struct Series {
    pub name: Option<String>,
    pub points: Vec<(f64, f64)>,
    pub color: Color,
    pub width: f32,
    pub style: LineStyle,
}

impl Series {
    pub fn new(name: impl Into<String>, points: Vec<(f64, f64)>, color: Color) -> Self {
        Self {
            name: Some(name.into()),
            points,
            color,
            width: 1.5,
            style: LineStyle::Solid,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn dashed(mut self) -> Self {
        self.style = LineStyle::Dashed;
        self
    }
}

/// A vertical line at one x value, for example a pit lap.
#[derive(Clone, Copy, Debug)]
pub struct Marker {
    pub x: f64,
    pub color: Color,
    pub width: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Plot {
    pub series: Vec<Series>,
    pub markers: Vec<Marker>,
    pub x_label: Option<String>,
    pub y_label: Option<String>,
}

/// A closed range of axis values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

impl Range {
    /// The position of `value` in the range, from 0.0 at `min` to 1.0 at `max`.
    pub fn fraction(&self, value: f64) -> f64 {
        (value - self.min) / (self.max - self.min)
    }
}

/// Fraction of the data span that the y axis adds above and below the data.
const Y_PADDING: f64 = 0.05;

/// The axis ranges for the values. Returns `None` when there are no values.
///
/// A range always has a span larger than zero, so that a flat line or a single point can be drawn.
pub fn axis_range(values: impl IntoIterator<Item = f64>, padding: f64) -> Option<Range> {
    let (min, max) =
        values
            .into_iter()
            .filter(|v| v.is_finite())
            .fold(None, |acc: Option<(f64, f64)>, v| match acc {
                None => Some((v, v)),
                Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
            })?;
    let span = max - min;
    if span <= f64::EPSILON {
        let half = (min.abs() * 0.1).max(0.5);
        return Some(Range {
            min: min - half,
            max: max + half,
        });
    }
    Some(Range {
        min: min - span * padding,
        max: max + span * padding,
    })
}

/// A tick step of 1, 2 or 5 times a power of 10, that gives about `target` ticks on `span`.
pub fn nice_step(span: f64, target: usize) -> f64 {
    if span <= 0.0 || !span.is_finite() || target == 0 {
        return 1.0;
    }
    let raw = span / target as f64;
    let magnitude = 10f64.powf(raw.log10().floor());
    let normalized = raw / magnitude;
    let factor = if normalized <= 1.0 {
        1.0
    } else if normalized <= 2.0 {
        2.0
    } else if normalized <= 5.0 {
        5.0
    } else {
        10.0
    };
    factor * magnitude
}

/// The multiples of `step` in `range`.
pub fn ticks(range: Range, step: f64) -> Vec<f64> {
    if step <= 0.0 || !step.is_finite() {
        return Vec::new();
    }
    let first = (range.min / step).ceil() as i64;
    let last = (range.max / step).floor() as i64;
    (first..=last).map(|i| i as f64 * step).collect()
}

/// The number of decimals that shows the difference between two ticks.
pub fn tick_decimals(step: f64) -> usize {
    if step >= 1.0 {
        0
    } else {
        (-step.log10().floor()) as usize
    }
}

const MARGIN_LEFT: f32 = 52.0;
const MARGIN_BOTTOM: f32 = 28.0;
const MARGIN_TOP: f32 = 8.0;
const MARGIN_RIGHT: f32 = 12.0;
const GRID_COLOR: Color = Color::rgb(45, 45, 55);
const AXIS_TEXT_COLOR: Color = GRAY;
const TICK_FONT: f32 = 10.0;
const LEGEND_FONT: f32 = 11.0;
const LEGEND_ROW: f32 = 15.0;
const DASH_LENGTH: f32 = 6.0;

impl Plot {
    /// The chart as an element of `height` px. It fills the width of its parent.
    pub fn render(self, height: f32) -> Div {
        div().w_full().h(px(height)).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    self.paint(&mut Painter::new(window, cx), edges(bounds))
                },
            )
            .size_full(),
        )
    }

    fn paint(&self, painter: &mut Painter, (left, top, right, bottom): (f32, f32, f32, f32)) {
        let x_values = self
            .series
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.0))
            .chain(self.markers.iter().map(|m| m.x));
        let y_values = self
            .series
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.1));
        let (Some(x_range), Some(y_range)) =
            (axis_range(x_values, 0.0), axis_range(y_values, Y_PADDING))
        else {
            return;
        };

        let plot_left = left + MARGIN_LEFT;
        let plot_right = right - MARGIN_RIGHT;
        let plot_top = top + MARGIN_TOP;
        let plot_bottom = bottom - MARGIN_BOTTOM;
        if plot_right <= plot_left || plot_bottom <= plot_top {
            return;
        }
        let to_x = |x: f64| plot_left + (plot_right - plot_left) * x_range.fraction(x) as f32;
        let to_y = |y: f64| plot_bottom - (plot_bottom - plot_top) * y_range.fraction(y) as f32;

        let y_step = nice_step(y_range.max - y_range.min, 5);
        let y_decimals = tick_decimals(y_step);
        for y in ticks(y_range, y_step) {
            let sy = to_y(y);
            painter.line(pt(plot_left, sy), pt(plot_right, sy), 1.0, GRID_COLOR);
            painter.text(
                pt(plot_left - 6.0, sy),
                Anchor::RightCenter,
                format!("{y:.y_decimals$}"),
                TICK_FONT,
                AXIS_TEXT_COLOR,
            );
        }
        // Laps are integers, so the x step is never smaller than 1.
        let x_step = nice_step(x_range.max - x_range.min, 8).max(1.0);
        for x in ticks(x_range, x_step) {
            let sx = to_x(x);
            painter.line(pt(sx, plot_top), pt(sx, plot_bottom), 1.0, GRID_COLOR);
            painter.text(
                pt(sx, plot_bottom + 4.0),
                Anchor::CenterTop,
                format!("{x:.0}"),
                TICK_FONT,
                AXIS_TEXT_COLOR,
            );
        }
        if let Some(label) = &self.x_label {
            painter.text(
                pt(plot_right, bottom),
                Anchor::RightBottom,
                label.clone(),
                TICK_FONT,
                AXIS_TEXT_COLOR,
            );
        }
        if let Some(label) = &self.y_label {
            painter.text(
                pt(left, top),
                Anchor::LeftTop,
                label.clone(),
                TICK_FONT,
                AXIS_TEXT_COLOR,
            );
        }

        for marker in &self.markers {
            let sx = to_x(marker.x);
            painter.line(
                pt(sx, plot_top),
                pt(sx, plot_bottom),
                marker.width,
                marker.color,
            );
        }

        for series in &self.series {
            let points: Vec<_> = series
                .points
                .iter()
                .map(|&(x, y)| pt(to_x(x), to_y(y)))
                .collect();
            match series.style {
                LineStyle::Solid => painter.polyline(&points, series.width, series.color),
                LineStyle::Dashed => {
                    for pair in points.windows(2) {
                        painter.dashed_line(
                            pair[0],
                            pair[1],
                            series.width,
                            DASH_LENGTH,
                            series.color,
                        );
                    }
                }
            }
        }

        let mut legend_y = plot_top + 4.0;
        for series in &self.series {
            let Some(name) = &series.name else { continue };
            painter.line(
                pt(plot_left + 8.0, legend_y + LEGEND_ROW / 2.0),
                pt(plot_left + 22.0, legend_y + LEGEND_ROW / 2.0),
                2.0,
                series.color,
            );
            painter.text(
                pt(plot_left + 28.0, legend_y + LEGEND_ROW / 2.0),
                Anchor::LeftCenter,
                name.clone(),
                LEGEND_FONT,
                series.color,
            );
            legend_y += LEGEND_ROW;
        }
    }
}

/// An element of `height` that holds `child`, with a gray placeholder text when there is no data.
pub fn empty_chart(height: f32, message: &str) -> impl IntoElement {
    div()
        .w_full()
        .h(px(height))
        .flex()
        .items_center()
        .justify_center()
        .child(super::text(message.to_string(), 18.0, GRAY))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn axis_range_of_no_values_is_none() {
        assert_eq!(axis_range([], 0.0), None);
        assert_eq!(axis_range([f64::NAN], 0.0), None);
    }

    #[test]
    fn axis_range_of_one_value_has_a_span() {
        let r = axis_range([2.5], 0.05).unwrap();
        assert!(r.min < 2.5 && r.max > 2.5);
    }

    #[test]
    fn axis_range_adds_padding() {
        let r = axis_range([0.0, 10.0], 0.1).unwrap();
        assert_eq!(
            r,
            Range {
                min: -1.0,
                max: 11.0
            }
        );
    }

    #[test]
    fn nice_step_uses_1_2_5() {
        assert_eq!(nice_step(10.0, 5), 2.0);
        assert_eq!(nice_step(1.0, 5), 0.2);
        assert_eq!(nice_step(100.0, 8), 20.0);
        assert_eq!(nice_step(7.0, 7), 1.0);
    }

    #[test]
    fn nice_step_of_a_bad_span_is_one() {
        assert_eq!(nice_step(0.0, 5), 1.0);
        assert_eq!(nice_step(f64::INFINITY, 5), 1.0);
        assert_eq!(nice_step(5.0, 0), 1.0);
    }

    #[test]
    fn ticks_are_the_multiples_in_range() {
        let r = Range { min: 0.5, max: 4.2 };
        assert_eq!(ticks(r, 1.0), vec![1.0, 2.0, 3.0, 4.0]);
        assert!(ticks(r, 0.0).is_empty());
    }

    #[test]
    fn tick_decimals_follow_the_step() {
        assert_eq!(tick_decimals(5.0), 0);
        assert_eq!(tick_decimals(0.5), 1);
        assert_eq!(tick_decimals(0.02), 2);
    }

    proptest! {
        #[test]
        fn axis_range_contains_all_values(values in prop::collection::vec(-1e4f64..1e4, 1..50)) {
            let r = axis_range(values.iter().copied(), Y_PADDING).unwrap();
            prop_assert!(r.max > r.min);
            for v in values {
                prop_assert!(r.min <= v && v <= r.max);
            }
        }

        #[test]
        fn nice_step_gives_a_sane_tick_count(span in 0.001f64..1e5, target in 2usize..12) {
            let step = nice_step(span, target);
            let count = span / step;
            prop_assert!(count <= target as f64 + 1e-9, "count {count}");
            prop_assert!(count >= target as f64 / 10.0 - 1e-9, "count {count}");
        }

        #[test]
        fn ticks_stay_in_range(min in -1e3f64..1e3, span in 0.01f64..1e3, target in 2usize..10) {
            let r = Range { min, max: min + span };
            for t in ticks(r, nice_step(span, target)) {
                prop_assert!(t >= r.min - 1e-9 && t <= r.max + 1e-9);
            }
        }
    }
}
