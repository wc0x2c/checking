//! A chart of one lap: the ride height of each corner, the dips, the tire temperatures, the speed and
//! the weight jacker, on the same x axis.
//!
//! `LapChart` finds a point by its exact x value and puts one mark on each lap. A lap trace has
//! thousands of points at uneven x values, so it has its own chart.

use std::ops::Range as IndexRange;
use std::sync::Arc;

use checking_iracingio::ibt::{Corners, Sample, TireTemperature};
use checking_iracingio::ride_height::DIP_HEIGHT_MM;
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

use super::paint::{Anchor, Painter, pt, rect};
use super::plot::{Range, axis_range, nice_step, tick_decimals, ticks};
use super::{Color, GRAY, LIGHT_GRAY, WHITE};

pub const DIP_COLOR: Color = Color::rgb(255, 60, 60);

/// One corner of the car: its name and its line color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub name: &'static str,
    pub color: Color,
}

/// The corners in the order of [`by_corner`].
pub const CORNERS: [Corner; 4] = [
    Corner {
        name: "LF",
        color: Color::rgb(0x33, 0x8c, 0xed),
    },
    Corner {
        name: "RF",
        color: Color::rgb(0xd2, 0x8e, 0x05),
    },
    Corner {
        name: "LR",
        color: Color::rgb(0x00, 0xa8, 0x88),
    },
    Corner {
        name: "RR",
        color: Color::rgb(0x98, 0x87, 0xef),
    },
];

/// The values in the order of [`CORNERS`].
pub fn by_corner<T>(corners: Corners<T>) -> [T; 4] {
    [
        corners.left_front,
        corners.right_front,
        corners.left_rear,
        corners.right_rear,
    ]
}

const KMH_PER_MPS: f32 = 3.6;
/// The weight jacker range of the Dallara IR18. The axis always shows it, so that the user can compare
/// laps.
const WEIGHT_JACKER_LIMITS: [f64; 2] = [-20.0, 20.0];
/// The axis of a recording without tire temperatures.
const EMPTY_TIRE_RANGE: Range = Range {
    min: 0.0,
    max: 100.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct TracePoint {
    /// The position on the lap in %.
    x: f64,
    height_mm: [f64; 4],
    /// `None` if the recording has no tire temperatures.
    tires: Option<[TireTemperature; 4]>,
    speed_kmh: f64,
    front_bar: Option<f64>,
    rear_bar: Option<f64>,
    /// `None` if the car has no weight jacker.
    weight_jacker: Option<f64>,
}

impl TracePoint {
    /// The mean of the temperatures across the tire, in °C.
    fn tire_temperature(&self, corner: usize) -> Option<f64> {
        self.tires
            .map(|tires| f64::from(tires[corner].mean()))
            .filter(|temperature| temperature.is_finite())
    }
}

/// The samples of one lap, prepared for the chart.
#[derive(Clone, Debug, PartialEq)]
pub struct LapTrace {
    points: Vec<TracePoint>,
    /// The points of each dip, for each corner.
    dips: [Vec<IndexRange<usize>>; 4],
    height_range: Range,
    tire_range: Range,
    speed_range: Range,
    weight_jacker_range: Range,
}

impl LapTrace {
    /// Returns `None` when there are no samples.
    pub fn new(samples: &[Sample]) -> Option<Self> {
        let points: Vec<TracePoint> = samples
            .iter()
            .enumerate()
            .map(|(index, sample)| TracePoint {
                x: lap_percent(sample.lap_fraction, index, samples.len()),
                height_mm: by_corner(sample.ride_height_mm).map(f64::from),
                tires: sample.tire_temperature_c.map(by_corner),
                speed_kmh: f64::from(sample.speed_mps * KMH_PER_MPS),
                front_bar: sample.front_bar.map(f64::from),
                rear_bar: sample.rear_bar.map(f64::from),
                weight_jacker: sample.weight_jacker.map(f64::from),
            })
            .collect();
        // The 0 mm line is always on the chart, also when the car stays far above it.
        let heights = points.iter().flat_map(|p| p.height_mm).chain([0.0]);
        let height_range = axis_range(heights, 0.05)?;
        let tire_temperatures = points
            .iter()
            .flat_map(|p| (0..CORNERS.len()).filter_map(|corner| p.tire_temperature(corner)));
        let tire_range = axis_range(tire_temperatures, 0.1).unwrap_or(EMPTY_TIRE_RANGE);
        let speed_range = axis_range(points.iter().map(|p| p.speed_kmh), 0.1)?;
        let weight_jacker = points.iter().filter_map(|p| p.weight_jacker);
        let weight_jacker_range = axis_range(weight_jacker.chain(WEIGHT_JACKER_LIMITS), 0.1)?;
        let dips = std::array::from_fn(|corner| {
            segments(
                samples
                    .iter()
                    .map(|sample| by_corner(sample.ride_height_mm)[corner] <= DIP_HEIGHT_MM),
            )
        });
        Some(Self {
            points,
            dips,
            height_range,
            tire_range,
            speed_range,
            weight_jacker_range,
        })
    }

    fn tire_label(&self) -> &'static str {
        if self.points.iter().any(|point| point.tires.is_some()) {
            "Tire surface (°C)"
        } else {
            "This recording has no tire temperatures"
        }
    }

    fn weight_jacker_label(&self) -> &'static str {
        if self
            .points
            .iter()
            .any(|point| point.weight_jacker.is_some())
        {
            "Weight jacker"
        } else {
            "This car has no weight jacker"
        }
    }

    /// The index of the point that is nearest to `x`, in %.
    fn nearest_point(&self, x: f64) -> Option<usize> {
        self.points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
            .map(|(index, _)| index)
    }

    /// The point of a dip where the corner is lowest.
    fn lowest_point(&self, corner: usize, dip: &IndexRange<usize>) -> Option<&TracePoint> {
        self.points
            .get(dip.clone())?
            .iter()
            .min_by(|a, b| a.height_mm[corner].total_cmp(&b.height_mm[corner]))
    }
}

/// The position on the lap in %, for the sample at `index` of `count`.
///
/// The lap number and the lap position of iRacing can change on different ticks. Thus the first
/// samples of a lap can be at 99.9%, and the last ones at 0.1%. They go to the correct end of the
/// axis, so that no line crosses the full chart.
fn lap_percent(lap_fraction: f32, index: usize, count: usize) -> f64 {
    let is_first_quarter = index * 4 < count;
    let is_last_quarter = index * 4 >= count * 3;
    let percent = f64::from(lap_fraction) * 100.0;
    if is_first_quarter && percent > 90.0 {
        0.0
    } else if is_last_quarter && percent < 10.0 {
        100.0
    } else {
        percent.clamp(0.0, 100.0)
    }
}

/// The index ranges of consecutive `true` values.
fn segments(values: impl Iterator<Item = bool>) -> Vec<IndexRange<usize>> {
    let mut segments: Vec<IndexRange<usize>> = Vec::new();
    for (index, _) in values.enumerate().filter(|(_, value)| *value) {
        match segments.last_mut() {
            Some(segment) if segment.end == index => segment.end += 1,
            _ => segments.push(index..index + 1),
        }
    }
    segments
}

const MARGIN_LEFT: f32 = 52.0;
const MARGIN_RIGHT: f32 = 12.0;
const MARGIN_TOP: f32 = 14.0;
const MARGIN_BOTTOM: f32 = 28.0;
const PANEL_GAP: f32 = 12.0;
/// The gap between the dips and the tires.
const LABEL_GAP: f32 = 16.0;
/// Height of the row that shows the dips of one corner.
const LANE_HEIGHT: f32 = 13.0;
const LANES_HEIGHT: f32 = LANE_HEIGHT * CORNERS.len() as f32;
const TIRE_HEIGHT: f32 = 80.0;
const SPEED_HEIGHT: f32 = 60.0;
const WEIGHT_JACKER_HEIGHT: f32 = 50.0;
/// A dip of 2 samples is narrower than one pixel, so each mark has a minimum width.
const MIN_DIP_WIDTH: f32 = 3.0;
const DIP_DOT_RADIUS: f32 = 3.0;
const LINE_WIDTH: f32 = 1.5;
const GRID_COLOR: Color = Color::rgb(45, 45, 55);
const FONT_SIZE: f32 = 10.0;
const HOVER_DOT_SIZE: f32 = 7.0;
const TOOLTIP_GAP: f32 = 8.0;

#[derive(Clone, Debug, IntoPlot)]
pub struct LapTraceChart {
    /// Keeps the hover state between frames. It must be unique on the page.
    pub id: ElementId,
    pub trace: Arc<LapTrace>,
}

impl LapTraceChart {
    /// The chart as an element that fills the free space of a flex column.
    pub fn render(self) -> Div {
        div().w_full().flex_1().min_h_0().child(self)
    }

    fn paint_lines(
        &self,
        layout: &Layout,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let caches = PathCaches::for_paint("lap-trace", window, cx);
        let mut slot = 0;
        let mut paint_line =
            |corner: usize,
             panel: &Panel,
             color: Color,
             value: fn(&TracePoint, usize) -> Option<f64>| {
                let area = panel.area + origin;
                let positions: Vec<Option<Point<Pixels>>> = self
                    .trace
                    .points
                    .iter()
                    .map(|point| {
                        Some(panel.position(point.x, value(point, corner)?)? - panel.area.origin)
                    })
                    .collect();
                // `Line` joins the points on the two sides of a point without a position. Draw one
                // line for each part, so that missing values make a gap.
                for part in segments(positions.iter().map(Option::is_some)) {
                    let line = Line::new()
                        .data(positions[part].iter().copied().flatten())
                        .x(|position| Some(position.x.into()))
                        .y(|position| Some(position.y.into()))
                        .stroke(color)
                        .stroke_width(px(LINE_WIDTH))
                        .curve(Curve::Linear);
                    caches.update(cx, |caches, _| {
                        line.paint_cached(&area, caches.slot(slot), window);
                    });
                    slot += 1;
                }
            };
        for (index, corner) in CORNERS.iter().enumerate() {
            paint_line(index, &layout.height, corner.color, |point, corner| {
                Some(point.height_mm[corner])
            });
            paint_line(
                index,
                &layout.tires,
                corner.color,
                TracePoint::tire_temperature,
            );
        }
        paint_line(0, &layout.speed, LIGHT_GRAY, |point, _| {
            Some(point.speed_kmh)
        });
        paint_line(0, &layout.weight_jacker, LIGHT_GRAY, |point, _| {
            point.weight_jacker
        });
    }

    /// Paints a red dot on the line at the lowest point of each dip, and a red mark in the row of
    /// the corner.
    fn paint_dips(&self, layout: &Layout, origin: Point<Pixels>, painter: &mut Painter) {
        let lanes = layout.lanes + origin;
        let left = f32::from(lanes.left());
        for (index, corner) in CORNERS.iter().enumerate() {
            let lane_top = f32::from(lanes.top()) + index as f32 * LANE_HEIGHT;
            let lane_center = lane_top + LANE_HEIGHT / 2.0;
            painter.text(
                pt(left - 6.0, lane_center),
                Anchor::RightCenter,
                corner.name,
                FONT_SIZE,
                GRAY,
            );
            painter.line(
                pt(left, lane_center),
                pt(f32::from(lanes.right()), lane_center),
                1.0,
                GRID_COLOR,
            );
            for dip in &self.trace.dips[index] {
                if let Some((start, end)) = layout.dip_span(&self.trace, dip) {
                    painter.rect_filled(
                        rect(
                            left + start,
                            lane_top + 1.0,
                            left + end,
                            lane_top + LANE_HEIGHT - 1.0,
                        ),
                        1.0,
                        DIP_COLOR,
                    );
                }
                let dot = self
                    .trace
                    .lowest_point(index, dip)
                    .and_then(|lowest| layout.height.position(lowest.x, lowest.height_mm[index]));
                if let Some(dot) = dot {
                    painter.circle(origin + dot, DIP_DOT_RADIUS, DIP_COLOR, None);
                }
            }
        }
    }
}

impl Plot for LapTraceChart {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(layout) = Layout::new(&self.trace, bounds.size) else {
            return;
        };
        let origin = bounds.origin;
        let height_area = layout.height.area + origin;
        layout.height.paint_axes(origin, 6, false, window, cx);
        layout.tires.paint_axes(origin, 4, false, window, cx);
        layout.speed.paint_axes(origin, 4, false, window, cx);
        layout.weight_jacker.paint_axes(origin, 3, true, window, cx);

        let mut painter = Painter::new(window, cx);
        if let Some(zero) = layout.height.y.tick(&f64::from(DIP_HEIGHT_MM)) {
            let zero_line = f32::from(height_area.top()) + zero;
            painter.rect_filled(
                rect(
                    f32::from(height_area.left()),
                    zero_line,
                    f32::from(height_area.right()),
                    f32::from(height_area.bottom()),
                ),
                0.0,
                DIP_COLOR.faded(0.12),
            );
            painter.line(
                point(height_area.left(), px(zero_line)),
                point(height_area.right(), px(zero_line)),
                1.0,
                WHITE,
            );
        }

        self.paint_lines(&layout, origin, window, cx);

        let mut painter = Painter::new(window, cx);
        self.paint_dips(&layout, origin, &mut painter);
        for (panel, label) in [
            (&layout.height, "mm"),
            (&layout.tires, self.trace.tire_label()),
            (&layout.speed, "km/h"),
            (&layout.weight_jacker, self.trace.weight_jacker_label()),
        ] {
            painter.text(
                panel.area.origin + origin,
                Anchor::LeftBottom,
                label,
                FONT_SIZE,
                GRAY,
            );
        }
        painter.text(
            point(height_area.right(), bounds.bottom()),
            Anchor::RightBottom,
            "Position on the lap (%)",
            FONT_SIZE,
            GRAY,
        );
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        let layout = Layout::new(&self.trace, bounds.size)?;
        if !layout.plots().contains(&position) {
            return None;
        }
        let index = self.trace.nearest_point(layout.percent_at(position.x))?;
        let hovered = &self.trace.points[index];
        let mut dots: Vec<Point<Pixels>> = hovered
            .height_mm
            .iter()
            .filter_map(|&height| layout.height.position(hovered.x, height))
            .collect();
        dots.extend((0..CORNERS.len()).filter_map(|corner| {
            layout
                .tires
                .position(hovered.x, hovered.tire_temperature(corner)?)
        }));
        dots.extend(layout.speed.position(hovered.x, hovered.speed_kmh));
        dots.extend(
            hovered
                .weight_jacker
                .and_then(|value| layout.weight_jacker.position(hovered.x, value)),
        );
        let cross_line = point(
            layout.plots().left() + px(layout.height.x.tick(&hovered.x)?),
            layout.plots().top(),
        );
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
        // The state stays for the fade after the cursor leaves, and the user can select a shorter
        // lap before the fade ends.
        let hovered = self.trace.points.get(state.index)?;
        let plots = Layout::new(&self.trace, bounds.size)?.plots();
        // A NaN height has no dot, so it must not use a color.
        let colors = CORNERS
            .iter()
            .zip(hovered.height_mm)
            .filter(|(_, height)| !height.is_nan())
            .map(|(corner, _)| corner.color)
            .chain(
                CORNERS
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| hovered.tire_temperature(*index).is_some())
                    .map(|(_, corner)| corner.color),
            )
            .chain([LIGHT_GRAY; 2]);
        let tooltip = Tooltip::new(cursor, bounds.size)
            .gap(px(TOOLTIP_GAP))
            .cross_line(
                CrossLine::new(state.cross_line).span(plots.top().into(), plots.size.height.into()),
            )
            .dots(
                state
                    .dots
                    .iter()
                    .zip(colors)
                    .map(|(&dot, color)| Dot::new(dot).size(px(HOVER_DOT_SIZE)).fill(color.into())),
            )
            .title(format!("{:.1}% of the lap", hovered.x));
        let tooltip = CORNERS
            .iter()
            .zip(hovered.height_mm)
            .fold(tooltip, |tooltip, (corner, height)| {
                tooltip.row(corner.color, corner.name, height_text(height))
            });
        let tooltip = CORNERS
            .iter()
            .zip(hovered.tires.iter().flatten())
            .fold(tooltip, |tooltip, (corner, tire)| {
                tooltip.row(
                    corner.color,
                    format!("{} in/mid/out", corner.name),
                    tire_text(tire),
                )
            })
            .row(
                LIGHT_GRAY,
                "Speed",
                format!("{:.0} km/h", hovered.speed_kmh),
            )
            .row(
                LIGHT_GRAY,
                "Weight jacker",
                adjustment_text(hovered.weight_jacker),
            )
            .row(
                LIGHT_GRAY,
                "FARB/RARB",
                format!(
                    "{}/{}",
                    adjustment_text(hovered.front_bar),
                    adjustment_text(hovered.rear_bar)
                ),
            );
        Some(tooltip.into_any_element())
    }
}

fn tire_text(tire: &TireTemperature) -> String {
    format!("{:.0}/{:.0}/{:.0} °C", tire.inner, tire.middle, tire.outer)
}

/// The value of a bar or of the weight jacker, or a dash if the car does not have it.
fn adjustment_text(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_string(), |value| format!("{value:.0}"))
}

fn height_text(height_mm: f64) -> String {
    if height_mm.is_nan() {
        "-".to_string()
    } else if height_mm <= f64::from(DIP_HEIGHT_MM) {
        format!("{} mm (dip)", millimeters_text(height_mm))
    } else {
        format!("{} mm", millimeters_text(height_mm))
    }
}

/// A height with one decimal. A height a little above 0 is "<0.1", because "0.0" looks like a dip.
/// A height a little below 0 is "0.0" and not "-0.0".
pub fn millimeters_text(height_mm: f64) -> String {
    if height_mm > 0.0 && height_mm < 0.05 {
        "<0.1".to_string()
    } else if height_mm.abs() < 0.05 {
        "0.0".to_string()
    } else {
        format!("{height_mm:.1}")
    }
}

/// An area of the chart with its own y axis. The scales give positions relative to `area`.
struct Panel {
    /// Relative to the top left corner of the chart.
    area: Bounds<Pixels>,
    x: ScaleLinear<f64>,
    y_range: Range,
    y: ScaleLinear<f64>,
}

impl Panel {
    fn new(area: Bounds<Pixels>, y_range: Range) -> Self {
        Self {
            area,
            x: ScaleLinear::new([0.0, 100.0], [0.0, f32::from(area.size.width)]),
            y_range,
            y: ScaleLinear::new(
                [y_range.min, y_range.max],
                [f32::from(area.size.height), 0.0],
            ),
        }
    }

    /// The position of a value, relative to the chart. A value that is NaN or infinite has no
    /// position.
    fn position(&self, x: f64, y: f64) -> Option<Point<Pixels>> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        Some(self.area.origin + pt(self.x.tick(&x)?, self.y.tick(&y)?))
    }

    fn paint_axes(
        &self,
        origin: Point<Pixels>,
        y_tick_count: usize,
        has_x_labels: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let area = self.area + origin;
        let x_ticks: Vec<(u32, f32)> = (0..=100)
            .step_by(10)
            .filter_map(|x| Some((x, self.x.tick(&f64::from(x))?)))
            .collect();
        let y_step = nice_step(self.y_range.max - self.y_range.min, y_tick_count);
        let y_decimals = tick_decimals(y_step);
        let y_ticks: Vec<(f64, f32)> = ticks(self.y_range, y_step)
            .into_iter()
            .filter_map(|y| Some((y, self.y.tick(&y)?)))
            .collect();
        Grid::new()
            .x(x_ticks.iter().map(|&(_, position)| px(position)))
            .y(y_ticks.iter().map(|&(_, position)| px(position)))
            .stroke(GRID_COLOR)
            .paint(&area, window);

        let label = |text: String, position: f32, align: TextAlign| {
            AxisText::new(text, px(position), GRAY.into())
                .font_size(px(FONT_SIZE))
                .align(align)
        };
        let x_labels = x_ticks
            .iter()
            .filter(|_| has_x_labels)
            .map(|&(x, position)| label(x.to_string(), position, TextAlign::Center));
        let y_labels = y_ticks
            .iter()
            .map(|&(y, position)| label(format!("{y:.y_decimals$}"), position, TextAlign::Right));
        PlotAxis::new()
            .x(area.size.height)
            .x_axis(false)
            .x_label(x_labels)
            .y(px(-4.0))
            .y_label_side(AxisLabelSide::Start)
            .y_label(y_labels)
            .paint(&area, window, cx);
    }
}

/// The parts of the chart from top to bottom. The areas are relative to the chart.
struct Layout {
    height: Panel,
    /// One row for each corner that shows where it dips.
    lanes: Bounds<Pixels>,
    tires: Panel,
    speed: Panel,
    weight_jacker: Panel,
}

impl Layout {
    /// Returns `None` when the chart is smaller than its fixed parts.
    fn new(trace: &LapTrace, chart_size: Size<Pixels>) -> Option<Self> {
        let width = f32::from(chart_size.width) - MARGIN_LEFT - MARGIN_RIGHT;
        let fixed_height = MARGIN_TOP
            + LANES_HEIGHT
            + TIRE_HEIGHT
            + SPEED_HEIGHT
            + WEIGHT_JACKER_HEIGHT
            + 3.0 * PANEL_GAP
            + LABEL_GAP
            + MARGIN_BOTTOM;
        let height = f32::from(chart_size.height) - fixed_height;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let area =
            |top: f32, height: f32| Bounds::new(pt(MARGIN_LEFT, top), size(px(width), px(height)));
        let lanes_top = MARGIN_TOP + height + PANEL_GAP;
        let tires_top = lanes_top + LANES_HEIGHT + LABEL_GAP;
        let speed_top = tires_top + TIRE_HEIGHT + PANEL_GAP;
        let weight_jacker_top = speed_top + SPEED_HEIGHT + PANEL_GAP;
        Some(Self {
            height: Panel::new(area(MARGIN_TOP, height), trace.height_range),
            lanes: area(lanes_top, LANES_HEIGHT),
            tires: Panel::new(area(tires_top, TIRE_HEIGHT), trace.tire_range),
            speed: Panel::new(area(speed_top, SPEED_HEIGHT), trace.speed_range),
            weight_jacker: Panel::new(
                area(weight_jacker_top, WEIGHT_JACKER_HEIGHT),
                trace.weight_jacker_range,
            ),
        })
    }

    /// The area from the top of the ride height to the bottom of the weight jacker.
    fn plots(&self) -> Bounds<Pixels> {
        self.height.area.union(&self.weight_jacker.area)
    }

    /// The position on the lap in %, at `x` px from the left side of the chart.
    fn percent_at(&self, x: Pixels) -> f64 {
        let area = self.height.area;
        f64::from(f32::from(x - area.left()) / f32::from(area.size.width)) * 100.0
    }

    /// The left and right edge of a dip mark, relative to the lanes.
    fn dip_span(&self, trace: &LapTrace, dip: &IndexRange<usize>) -> Option<(f32, f32)> {
        let points = trace.points.get(dip.clone())?;
        let start = self.height.x.tick(&points.first()?.x)?;
        let end = self.height.x.tick(&points.last()?.x)?;
        let center = (start + end) / 2.0;
        let half = ((end - start) / 2.0).max(MIN_DIP_WIDTH / 2.0);
        Some((center - half, center + half))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIRE: TireTemperature = TireTemperature {
        inner: 90.0,
        middle: 84.0,
        outer: 78.0,
    };

    fn sample(lap_fraction: f32, left_front_mm: f32) -> Sample {
        Sample {
            lap_fraction,
            speed_mps: 100.0,
            front_bar: Some(6.0),
            rear_bar: Some(4.0),
            weight_jacker: Some(-20.0),
            ride_height_mm: Corners {
                left_front: left_front_mm,
                right_front: 10.0,
                left_rear: 20.0,
                right_rear: 30.0,
            },
            tire_temperature_c: Some(Corners {
                left_front: TIRE,
                right_front: TIRE,
                left_rear: TIRE,
                right_rear: TIRE,
            }),
            ..Sample::default()
        }
    }

    /// The area for the values is 100 px wide.
    const CHART_SIZE: Size<Pixels> = Size {
        width: px(MARGIN_LEFT + 100.0 + MARGIN_RIGHT),
        height: px(500.0),
    };

    #[test]
    fn segments_join_consecutive_values() {
        let values = [true, false, true, true, false, false, true];
        assert_eq!(segments(values.into_iter()), vec![0..1, 2..4, 6..7]);
    }

    #[test]
    fn a_missing_height_ends_a_dip() {
        let trace = LapTrace::new(&[-1.0, f32::NAN, -1.0].map(|height| sample(0.5, height)))
            .expect("the lap has samples");
        assert_eq!(trace.dips[0], [0..1, 2..3]);
    }

    #[test]
    fn lap_percent_puts_early_and_late_samples_at_the_ends() {
        assert_eq!(lap_percent(0.999, 0, 100), 0.0);
        assert_eq!(lap_percent(0.001, 99, 100), 100.0);
        assert_eq!(lap_percent(0.5, 0, 100), 50.0);
        assert_eq!(lap_percent(0.001, 1, 100), f64::from(0.001f32) * 100.0);
        assert_eq!(lap_percent(1.0, 99, 100), 100.0);
    }

    #[test]
    fn trace_keeps_each_sample_and_the_dips_of_each_corner() {
        let trace = LapTrace::new(&[
            sample(0.25, 5.0),
            sample(0.5, -1.0),
            sample(0.75, 5.0),
            sample(0.8, 0.0),
        ])
        .expect("the lap has samples");
        assert_eq!(
            trace.points[1],
            TracePoint {
                x: 50.0,
                height_mm: [-1.0, 10.0, 20.0, 30.0],
                tires: Some([TIRE; 4]),
                speed_kmh: 360.0,
                front_bar: Some(6.0),
                rear_bar: Some(4.0),
                weight_jacker: Some(-20.0),
            }
        );
        assert_eq!(trace.points.len(), 4);
        assert_eq!(trace.dips, [vec![1..2, 3..4], vec![], vec![], vec![]]);
    }

    #[test]
    fn trace_without_dips_still_shows_0_mm() {
        let trace = LapTrace::new(&[sample(0.5, 15.0)]).expect("the lap has samples");
        assert!(trace.height_range.min < 0.0 && trace.height_range.max > 30.0);
        assert_eq!(LapTrace::new(&[]), None);
    }

    #[test]
    fn a_car_without_a_weight_jacker_says_so() {
        let with = sample(0.5, 5.0);
        let without = Sample {
            weight_jacker: None,
            ..with
        };
        let label = |sample| {
            LapTrace::new(&[sample])
                .expect("the lap has samples")
                .weight_jacker_label()
        };
        assert_eq!(label(with), "Weight jacker");
        assert_eq!(label(without), "This car has no weight jacker");
        assert_eq!([Some(-3.0), None].map(adjustment_text), ["-3", "-"]);
    }

    #[test]
    fn tire_temperatures_are_the_mean_across_the_tire() {
        let hot = sample(0.5, 5.0);
        let trace = LapTrace::new(&[hot]).expect("the lap has samples");
        assert_eq!(trace.points[0].tire_temperature(3), Some(84.0));
        assert_eq!(trace.tire_label(), "Tire surface (°C)");
        assert_eq!(tire_text(&TIRE), "90/84/78 °C");

        let without = Sample {
            tire_temperature_c: None,
            ..hot
        };
        let trace = LapTrace::new(&[without]).expect("the lap has samples");
        assert_eq!(trace.points[0].tire_temperature(3), None);
        assert_eq!(trace.tire_range, EMPTY_TIRE_RANGE);
        assert_eq!(
            trace.tire_label(),
            "This recording has no tire temperatures"
        );
    }

    #[test]
    fn values_that_are_not_finite_have_no_position() {
        let trace = LapTrace::new(&[sample(0.5, 5.0)]).expect("the lap has samples");
        let layout = Layout::new(&trace, CHART_SIZE).expect("the chart has space");
        assert!(layout.height.position(50.0, 5.0).is_some());
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(layout.height.position(50.0, bad), None);
            assert_eq!(layout.height.position(bad, 5.0), None);
        }
    }

    #[test]
    fn lowest_point_is_the_minimum_of_the_dip() {
        let trace = LapTrace::new(&[sample(0.2, -1.0), sample(0.4, -4.0), sample(0.6, -2.0)])
            .expect("the lap has samples");
        assert_eq!(trace.lowest_point(0, &(0..3)), Some(&trace.points[1]));
    }

    #[test]
    fn a_short_dip_has_the_minimum_width() {
        let trace = LapTrace::new(&[sample(0.0, 5.0), sample(0.5, -1.0), sample(0.75, -1.0)])
            .expect("the lap has samples");
        let layout = Layout::new(&trace, CHART_SIZE).expect("the chart has space");
        assert_eq!(layout.dip_span(&trace, &(1..2)), Some((48.5, 51.5)));
        assert_eq!(layout.dip_span(&trace, &(1..3)), Some((50.0, 75.0)));
    }

    #[test]
    fn cursor_position_finds_the_nearest_point() {
        let trace = LapTrace::new(&[sample(0.0, 5.0), sample(0.5, 5.0), sample(0.75, 5.0)])
            .expect("the lap has samples");
        let layout = Layout::new(&trace, CHART_SIZE).expect("the chart has space");
        let nearest = |x: f32| trace.nearest_point(layout.percent_at(px(MARGIN_LEFT + x)));
        assert_eq!([0.0, 40.0, 99.0].map(nearest), [Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn layout_without_space_is_none() {
        let trace = LapTrace::new(&[sample(0.5, 5.0)]).expect("the lap has samples");
        assert!(Layout::new(&trace, size(px(MARGIN_LEFT), px(400.0))).is_none());
        assert!(Layout::new(&trace, size(px(400.0), px(LANES_HEIGHT + SPEED_HEIGHT))).is_none());
    }

    #[test]
    fn height_text_names_a_dip() {
        assert_eq!(height_text(-1.25), "-1.2 mm (dip)");
        assert_eq!(height_text(0.0), "0.0 mm (dip)");
        assert_eq!(height_text(-0.04), "0.0 mm (dip)");
        assert_eq!(height_text(0.04), "<0.1 mm");
        assert_eq!(height_text(3.0), "3.0 mm");
        assert_eq!(height_text(f64::NAN), "-");
    }
}
