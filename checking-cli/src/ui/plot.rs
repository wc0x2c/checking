//! A line chart with a lap axis: data lines, flat reference lines and vertical markers.
//!
//! It uses the scales, grid, axes, lines and tooltip of `gpui-component`. The `LineChart` of that
//! crate does not fit, because it draws one line and puts the points at equal distances. The fuel
//! charts have many lines, and a lap without a value must keep its space on the axis.

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, IntoElement, ParentElement, Pixels, Point, Size,
    Styled, TextAlign, Window, div, point, px, size,
};
use gpui_component::plot::scale::{Scale, ScaleLinear};
use gpui_component::plot::shape::Line;
use gpui_component::plot::tooltip::{CrossLine, Dot, Tooltip};
use gpui_component::plot::{
    AxisLabelSide, AxisText, Curve, Grid, IntoPlot, PathCaches, Plot, PlotAxis, TooltipState,
};

use super::paint::{Anchor, Painter, pt};
use super::{Color, GRAY};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStyle {
    Solid,
    Dashed,
}

/// One line of the chart.
#[derive(Clone, Debug)]
pub struct Series {
    /// The name in the tooltip.
    name: String,
    /// The text in the legend.
    legend: String,
    points: Vec<(f64, f64)>,
    color: Color,
    width: f32,
    style: LineStyle,
}

impl Series {
    /// Drops the points that are not finite, because one such point makes gpui drop the full line.
    pub fn new(name: impl Into<String>, mut points: Vec<(f64, f64)>, color: Color) -> Self {
        points.retain(|(x, y)| x.is_finite() && y.is_finite());
        let name = name.into();
        Self {
            legend: name.clone(),
            name,
            points,
            color,
            width: 1.5,
            style: LineStyle::Solid,
        }
    }

    /// Replaces the text in the legend, which is the name by default.
    pub fn legend(mut self, legend: impl Into<String>) -> Self {
        self.legend = legend.into();
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn dashed(mut self) -> Self {
        self.style = LineStyle::Dashed;
        self
    }

    fn value_at(&self, lap: f64) -> Option<f64> {
        self.points.iter().find(|p| p.0 == lap).map(|p| p.1)
    }
}

/// A vertical line at one x value, for example a pit lap.
#[derive(Clone, Copy, Debug)]
pub struct Marker {
    pub x: f64,
    pub color: Color,
    pub width: f32,
}

/// A closed range of axis values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

/// Fraction of the data span that the y axis adds above and below the data.
const Y_PADDING: f64 = 0.05;

/// A span smaller than this part of the values is only the rounding error of `f32` telemetry. The fuel
/// of a lap is the difference of two much larger fuel levels, so its relative error is larger too.
const MIN_RELATIVE_SPAN: f64 = 1e-4;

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
    if span <= (min.abs().max(max.abs()) * MIN_RELATIVE_SPAN).max(f64::EPSILON) {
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
const LEGEND_HEIGHT: f32 = 15.0;
const MARGIN_TOP: f32 = LEGEND_HEIGHT + 8.0;
const MARGIN_RIGHT: f32 = 12.0;
const GRID_COLOR: Color = Color::rgb(45, 45, 55);
const AXIS_TEXT_COLOR: Color = GRAY;
const TICK_FONT: f32 = 10.0;
const LEGEND_FONT: f32 = 11.0;
const LEGEND_LINE_WIDTH: f32 = 14.0;
/// Space between two legend entries.
const LEGEND_GAP: f32 = 16.0;
const DASH_LENGTH: f32 = 6.0;
const HOVER_DOT_SIZE: f32 = 7.0;
const SINGLE_POINT_RADIUS: f32 = 3.0;
/// Space between the cursor and the tooltip.
const TOOLTIP_GAP: f32 = 8.0;

#[derive(Clone, Debug, IntoPlot)]
pub struct LapChart {
    /// Keeps the hover state between frames. It must be unique on the page.
    pub id: ElementId,
    pub series: Vec<Series>,
    pub markers: Vec<Marker>,
    pub x_label: Option<String>,
    pub y_label: Option<String>,
}

impl LapChart {
    /// The chart as an element of `height` px. It fills the width of its parent.
    pub fn render(self, height: f32) -> Div {
        div().w_full().h(px(height)).child(self)
    }

    /// The laps that have a point in one or more series, in order.
    fn laps(&self) -> Vec<f64> {
        let mut laps: Vec<f64> = self
            .series
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.0))
            .collect();
        laps.sort_by(f64::total_cmp);
        laps.dedup();
        laps
    }

    fn paint_axes(&self, layout: &Layout, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        // Laps are integers, so the x step is never smaller than 1.
        let x_step = nice_step(layout.x_range.max - layout.x_range.min, 8).max(1.0);
        let x_ticks: Vec<(f64, f32)> = ticks(layout.x_range, x_step)
            .into_iter()
            .filter_map(|x| Some((x, layout.x.tick(&x)?)))
            .collect();
        let y_step = nice_step(layout.y_range.max - layout.y_range.min, 5);
        let y_decimals = tick_decimals(y_step);
        let y_ticks: Vec<(f64, f32)> = ticks(layout.y_range, y_step)
            .into_iter()
            .filter_map(|y| Some((y, layout.y.tick(&y)?)))
            .collect();

        Grid::new()
            .x(x_ticks.iter().map(|&(_, position)| px(position)))
            .y(y_ticks.iter().map(|&(_, position)| px(position)))
            .stroke(GRID_COLOR)
            .paint(&area, window);
        let label = |text: String, position: f32, align: TextAlign| {
            AxisText::new(text, px(position), AXIS_TEXT_COLOR.into())
                .font_size(px(TICK_FONT))
                .align(align)
        };
        PlotAxis::new()
            .x(area.size.height)
            .x_axis(false)
            .x_label(
                x_ticks
                    .iter()
                    .map(|&(x, position)| label(format!("{x:.0}"), position, TextAlign::Center)),
            )
            .y(px(-4.0))
            .y_label_side(AxisLabelSide::Start)
            .y_label(y_ticks.iter().map(|&(y, position)| {
                label(format!("{y:.y_decimals$}"), position, TextAlign::Right)
            }))
            .paint(&area, window, cx);
    }

    fn paint_series(
        &self,
        layout: &Layout,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let caches = PathCaches::for_paint("series", window, cx);
        for (index, series) in self.series.iter().enumerate() {
            // A line needs two points, so a chart with only one lap would look empty.
            if let [point] = series.points[..] {
                if let Some(center) = layout.position(point) {
                    Painter::new(window, cx).circle(
                        area.origin + center,
                        SINGLE_POINT_RADIUS,
                        series.color,
                        None,
                    );
                }
                continue;
            }
            match series.style {
                LineStyle::Solid => {
                    let x = layout.x.clone();
                    let y = layout.y.clone();
                    let line = Line::new()
                        .data(series.points.iter().copied())
                        .x(move |p| x.tick(&p.0))
                        .y(move |p| y.tick(&p.1))
                        .stroke(series.color)
                        .stroke_width(px(series.width))
                        .curve(Curve::Linear);
                    caches.update(cx, |caches, _| {
                        line.paint_cached(&area, caches.slot(index), window);
                    });
                }
                // `Line` has no dashes.
                LineStyle::Dashed => {
                    let points: Vec<_> = series
                        .points
                        .iter()
                        .filter_map(|&p| Some(area.origin + layout.position(p)?))
                        .collect();
                    Painter::new(window, cx).dashed_polyline(
                        &points,
                        series.width,
                        DASH_LENGTH,
                        series.color,
                    );
                }
            }
        }
    }

    /// Paints the legend in one row above the plot area, so that it does not hide a line.
    fn paint_legend(&self, painter: &mut Painter, left: f32, top: f32) {
        let center = top + LEGEND_HEIGHT / 2.0;
        let mut x = left;
        for series in &self.series {
            painter.line(
                pt(x, center),
                pt(x + LEGEND_LINE_WIDTH, center),
                2.0,
                series.color,
            );
            x += LEGEND_LINE_WIDTH + 6.0;
            x += painter.text(
                pt(x, center),
                Anchor::LeftCenter,
                series.legend.clone(),
                LEGEND_FONT,
                series.color,
            );
            x += LEGEND_GAP;
        }
    }
}

impl Plot for LapChart {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(layout) = Layout::new(self, bounds.size) else {
            return;
        };
        let area = layout.area + bounds.origin;
        self.paint_axes(&layout, area, window, cx);

        let mut painter = Painter::new(window, cx);
        if let Some(label) = &self.x_label {
            painter.text(
                point(area.right(), bounds.bottom()),
                Anchor::RightBottom,
                label.clone(),
                TICK_FONT,
                AXIS_TEXT_COLOR,
            );
        }
        if let Some(label) = &self.y_label {
            painter.text(
                bounds.origin,
                Anchor::LeftTop,
                label.clone(),
                TICK_FONT,
                AXIS_TEXT_COLOR,
            );
        }
        for marker in &self.markers {
            let Some(x) = layout.x.tick(&marker.x) else {
                continue;
            };
            let x = area.left() + px(x);
            painter.line(
                point(x, area.top()),
                point(x, area.bottom()),
                marker.width,
                marker.color,
            );
        }

        self.paint_series(&layout, area, window, cx);
        self.paint_legend(
            &mut Painter::new(window, cx),
            f32::from(area.left()),
            f32::from(bounds.top()),
        );
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        let layout = Layout::new(self, bounds.size)?;
        if !layout.area.contains(&position) {
            return None;
        }
        let laps = self.laps();
        let index = layout.nearest_lap(&laps, position.x)?;
        let lap = laps[index];
        let cross_line = point(
            layout.area.left() + px(layout.x.tick(&lap)?),
            layout.area.top(),
        );
        let dots = self
            .series
            .iter()
            .filter_map(|s| layout.position((lap, s.value_at(lap)?)))
            .map(|dot| layout.area.origin + dot)
            .collect();
        Some(TooltipState::new(index, cross_line, dots))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        // The state stays for the fade after the cursor leaves, and the laps can change before the
        // fade ends.
        let lap = *self.laps().get(state.index)?;
        let area = Layout::new(self, bounds.size)?.area;
        let hovered: Vec<(&Series, f64)> = self
            .series
            .iter()
            .filter_map(|s| Some((s, s.value_at(lap)?)))
            .collect();
        let tooltip = Tooltip::new(cursor, bounds.size)
            .gap(px(TOOLTIP_GAP))
            .cross_line(
                CrossLine::new(state.cross_line).span(area.top().into(), area.size.height.into()),
            )
            .dots(state.dots.iter().zip(&hovered).map(|(&dot, (series, _))| {
                Dot::new(dot)
                    .size(px(HOVER_DOT_SIZE))
                    .fill(series.color.into())
            }))
            .title(format!("Lap {lap:.0}"));
        let tooltip = hovered.iter().fold(tooltip, |tooltip, (series, value)| {
            tooltip.row(series.color, series.name.clone(), format!("{value:.3} L"))
        });
        Some(tooltip.into_any_element())
    }
}

/// Where the axes and the values of a chart go.
struct Layout {
    /// The area inside the margins, relative to the top left corner of the chart.
    area: Bounds<Pixels>,
    x_range: Range,
    y_range: Range,
    /// The scales give positions relative to `area`.
    x: ScaleLinear<f64>,
    y: ScaleLinear<f64>,
}

impl Layout {
    /// Returns `None` when the chart has no values or is smaller than its margins.
    fn new(chart: &LapChart, chart_size: Size<Pixels>) -> Option<Self> {
        let points = || chart.series.iter().flat_map(|s| s.points.iter());
        let marker_laps = chart.markers.iter().map(|m| m.x);
        let x_range = axis_range(points().map(|p| p.0).chain(marker_laps), 0.0)?;
        let y_range = axis_range(points().map(|p| p.1), Y_PADDING)?;

        let width = f32::from(chart_size.width) - MARGIN_LEFT - MARGIN_RIGHT;
        let height = f32::from(chart_size.height) - MARGIN_TOP - MARGIN_BOTTOM;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        Some(Self {
            area: Bounds::new(pt(MARGIN_LEFT, MARGIN_TOP), size(px(width), px(height))),
            x_range,
            y_range,
            x: ScaleLinear::new([x_range.min, x_range.max], [0.0, width]),
            y: ScaleLinear::new([y_range.min, y_range.max], [height, 0.0]),
        })
    }

    /// The position of a data point, relative to `area`.
    fn position(&self, (x, y): (f64, f64)) -> Option<Point<Pixels>> {
        Some(pt(self.x.tick(&x)?, self.y.tick(&y)?))
    }

    /// The index of the lap that is nearest to `x`, which is relative to the chart.
    fn nearest_lap(&self, laps: &[f64], x: Pixels) -> Option<usize> {
        let x = f32::from(x - self.area.left());
        laps.iter()
            .enumerate()
            .filter_map(|(index, lap)| Some((index, (self.x.tick(lap)? - x).abs())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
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
    use bolero::{check, generator::*};

    use super::*;
    use crate::testing::floats;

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
    fn axis_range_does_not_zoom_in_on_rounding_errors() {
        // The fuel of two equal laps, from fuel levels near 60 L.
        let laps = [60.0f32 - 57.4, 57.4 - 54.8].map(f64::from);
        assert_ne!(laps[0], laps[1]);
        let range = axis_range(laps, Y_PADDING).unwrap();
        assert!(range.max - range.min >= 1.0, "{range:?}");
    }

    #[test]
    fn a_series_drops_points_that_are_not_finite() {
        let points = vec![
            (1.0, 2.0),
            (2.0, f64::NAN),
            (f64::INFINITY, 3.0),
            (4.0, 5.0),
        ];
        assert_eq!(
            Series::new("Fuel", points, GRAY).points,
            [(1.0, 2.0), (4.0, 5.0)]
        );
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

    /// The area of this chart is 100 x 100 px at (52, 8). Lap 3 has no fuel value.
    const CHART_SIZE: Size<Pixels> = Size {
        width: px(MARGIN_LEFT + 100.0 + MARGIN_RIGHT),
        height: px(MARGIN_TOP + 100.0 + MARGIN_BOTTOM),
    };

    fn chart_with_a_skipped_lap() -> LapChart {
        LapChart {
            id: "test".into(),
            series: vec![
                Series::new("Fuel", vec![(1.0, 2.0), (2.0, 3.0), (5.0, 4.0)], GRAY),
                Series::new("AVG", (1..=5).map(|x| (x as f64, 3.0)).collect(), GRAY),
            ],
            markers: vec![],
            x_label: None,
            y_label: None,
        }
    }

    #[test]
    fn laps_are_the_sorted_laps_of_all_series() {
        assert_eq!(
            chart_with_a_skipped_lap().laps(),
            vec![1.0, 2.0, 3.0, 4.0, 5.0]
        );
    }

    #[test]
    fn a_skipped_lap_has_no_value() {
        let chart = chart_with_a_skipped_lap();
        assert_eq!(chart.series[0].value_at(3.0), None);
        assert_eq!(chart.series[0].value_at(5.0), Some(4.0));
    }

    #[test]
    fn layout_puts_laps_at_their_lap_number() {
        let layout = Layout::new(&chart_with_a_skipped_lap(), CHART_SIZE).unwrap();
        let x: Vec<_> = [1.0, 2.0, 5.0]
            .iter()
            .map(|lap| layout.x.tick(lap))
            .collect();
        assert_eq!(x, vec![Some(0.0), Some(25.0), Some(100.0)]);
        // The y axis goes up, so a larger value is nearer to the top.
        assert!(layout.y.tick(&4.0) < layout.y.tick(&2.0));
    }

    #[test]
    fn layout_includes_the_markers() {
        let mut chart = chart_with_a_skipped_lap();
        chart.markers.push(Marker {
            x: 9.0,
            color: GRAY,
            width: 1.0,
        });
        let layout = Layout::new(&chart, CHART_SIZE).unwrap();
        assert_eq!(layout.x_range, Range { min: 1.0, max: 9.0 });
    }

    #[test]
    fn layout_without_values_or_space_is_none() {
        let mut chart = chart_with_a_skipped_lap();
        assert!(Layout::new(&chart, size(px(MARGIN_LEFT), px(200.0))).is_none());
        assert!(Layout::new(&chart, size(px(200.0), px(MARGIN_BOTTOM))).is_none());
        chart.series.clear();
        assert!(Layout::new(&chart, CHART_SIZE).is_none());
    }

    #[test]
    fn nearest_lap_is_relative_to_the_chart() {
        let chart = chart_with_a_skipped_lap();
        let layout = Layout::new(&chart, CHART_SIZE).unwrap();
        let laps = chart.laps();
        let nearest = |x: f32| layout.nearest_lap(&laps, px(MARGIN_LEFT + x));
        assert_eq!(nearest(0.0), Some(0));
        assert_eq!(nearest(30.0), Some(1));
        assert_eq!(nearest(99.0), Some(4));
        assert_eq!(layout.nearest_lap(&[], px(60.0)), None);
    }

    #[test]
    fn axis_range_contains_all_values() {
        check!()
            .with_generator(
                produce::<Vec<f64>>()
                    .with()
                    .len(1usize..50)
                    .values(floats(-1e4f64, 1e4)),
            )
            .cloned()
            .for_each(|values| {
                let r = axis_range(values.iter().copied(), Y_PADDING).unwrap();
                assert!(r.max > r.min);
                for v in values {
                    assert!(r.min <= v && v <= r.max);
                }
            });
    }

    #[test]
    fn nice_step_gives_a_sane_tick_count() {
        check!()
            .with_generator((floats(0.001f64, 1e5), 2usize..12))
            .cloned()
            .for_each(|(span, target)| {
                let step = nice_step(span, target);
                let count = span / step;
                assert!(count <= target as f64 + 1e-9, "count {count}");
                assert!(count >= target as f64 / 10.0 - 1e-9, "count {count}");
            });
    }

    #[test]
    fn ticks_stay_in_range() {
        check!()
            .with_generator((floats(-1e3f64, 1e3), floats(0.01f64, 1e3), 2usize..10))
            .cloned()
            .for_each(|(min, span, target)| {
                let r = Range {
                    min,
                    max: min + span,
                };
                for t in ticks(r, nice_step(span, target)) {
                    assert!(t >= r.min - 1e-9 && t <= r.max + 1e-9);
                }
            });
    }
}
