//! The overlay windows: small transparent windows on top of the game.
//!
//! Each overlay is one [`OverlayKind`]. All kinds use the same window type, [`OverlayView`]. The app
//! opens and closes the windows when the user turns them on or off on the Options page (see
//! `app::sync_overlays`).

use std::time::Instant;

use checking_fuel::AppState;
use checking_protocol::DriverInfo;
use gpui::{
    AnyElement, Context, DispatchPhase, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, Size, Styled, Window, WindowControlArea, canvas, div,
    prelude::FluentBuilder as _, px, size,
};

use crate::app::AppModel;
use crate::cards::{self, CardRate, FUEL_TO_ADD_CARD_MARGIN_X, FUEL_TO_ADD_CARD_WIDTH};
use crate::config::{
    MinimapMode, OverlayConfig, OverlayWindowConfig, RadarOverlayConfig, RelativeOverlayConfig,
};
use crate::lap_fuel::{LapFuelView, Strategy, analyze_lap_fuel, strategy_lap_fuel};
use crate::radar::{RadarTarget, analyze_radar, bar_bounds_px};
use crate::relative::relative_gap;
use crate::ui::paint::{Anchor, Painter, edges, pt, rect};
use crate::ui::{
    self, AVG_COLOR, CARD_BORDER_COLOR, CAUTION_TEXT_COLOR, Color, GRAY, LIGHT_GRAY, LOW_COLOR,
    MAX_COLOR, OVERLAY_CARD_OPACITY, PANEL_BORDER_COLOR, PUSH_COLOR, WHITE, num, text,
};

/// Height of the row with the values of the scale ends.
const LAP_FUEL_LABEL_ROW: f32 = 14.0;

/// Height of the ticks on the lap fuel scale.
const LAP_FUEL_TICK_HEIGHT: f32 = 30.0;

/// Height of the lap fuel scale. An empty row below the ticks has the same height as the row of
/// values above them, so that the line is in the vertical center of the card.
const LAP_FUEL_SCALE_HEIGHT: f32 = 2.0 * LAP_FUEL_LABEL_ROW + LAP_FUEL_TICK_HEIGHT;

/// Radius of the dot of the last lap.
const LAP_FUEL_DOT_RADIUS: f32 = 6.0;

/// Vertical inner margin of the lap fuel card. The horizontal margin is the margin of the fuel to
/// add card, so that the two cards have the same width.
const LAP_FUEL_CARD_MARGIN_Y: f32 = 10.0;

/// Space between the fuel to add card and the lap fuel card.
const LAP_FUEL_CARD_GAP: f32 = 4.0;

/// Width of one radar strip. Its height is the height of the overlay.
const RADAR_STRIP_WIDTH: f32 = 24.0;

/// Height of the minimap in the relative overlay.
const MINIMAP_HEIGHT: f32 = 20.0;

/// Space below the minimap.
const MINIMAP_GAP: f32 = 12.0;

/// The outer margin, the border and the inner margin of the relative card.
const RELATIVE_CARD_EDGE: f32 = 15.0;

const RELATIVE_HEADING_HEIGHT: f32 = 24.0;

/// Space below the heading of the relative overlay.
const RELATIVE_HEADING_GAP: f32 = 8.0;

const DRIVER_ROW_HEIGHT: f32 = 30.0;

/// Space below each driver row.
const DRIVER_ROW_GAP: f32 = 4.0;

/// Size of the corner that resizes an unlocked overlay.
const RESIZE_GRIP_SIZE: f32 = 14.0;

/// The smallest size that the resize grip gives an overlay, so that the grip stays usable.
const MIN_OVERLAY_SIZE: (f32, f32) = (60.0, 40.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayKind {
    LapsRemaining,
    FuelToAdd,
    AvgLapsLeft,
    PushLapsLeft,
    LowLapsLeft,
    MaxLapsLeft,
    Relative,
    Pedal,
    RadarLeft,
    RadarRight,
}

/// How the size of an overlay window is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverlaySize {
    /// The window takes the size of its card. The size depends on the fonts, so the overlay
    /// measures the card after the layout.
    FitContent,
    /// The user sets the size, and the config keeps it.
    FromConfig,
}

impl OverlayKind {
    pub const ALL: [Self; 10] = [
        Self::LapsRemaining,
        Self::FuelToAdd,
        Self::AvgLapsLeft,
        Self::PushLapsLeft,
        Self::LowLapsLeft,
        Self::MaxLapsLeft,
        Self::Relative,
        Self::Pedal,
        Self::RadarLeft,
        Self::RadarRight,
    ];

    /// The name on the Options page and in the window title.
    pub fn title(self) -> &'static str {
        match self {
            Self::LapsRemaining => "Laps Remaining",
            Self::FuelToAdd => "Fuel to Add",
            Self::AvgLapsLeft => "AVG Laps Left",
            Self::PushLapsLeft => "PUSH Laps Left",
            Self::LowLapsLeft => "LOW Laps Left",
            Self::MaxLapsLeft => "MAX Laps Left",
            Self::Relative => "Relative Standings",
            Self::Pedal => "Pedal Inputs",
            Self::RadarLeft => "Radar Left",
            Self::RadarRight => "Radar Right",
        }
    }

    pub fn window_config(self, config: &OverlayConfig) -> &OverlayWindowConfig {
        match self {
            Self::LapsRemaining => &config.laps_remaining,
            Self::FuelToAdd => &config.fuel_to_add,
            Self::AvgLapsLeft => &config.avg_laps_left,
            Self::PushLapsLeft => &config.push_laps_left,
            Self::LowLapsLeft => &config.low_laps_left,
            Self::MaxLapsLeft => &config.max_laps_left,
            Self::Relative => &config.relative.window,
            Self::Pedal => &config.pedal.window,
            Self::RadarLeft => &config.radar_left,
            Self::RadarRight => &config.radar_right,
        }
    }

    pub fn window_config_mut(self, config: &mut OverlayConfig) -> &mut OverlayWindowConfig {
        match self {
            Self::LapsRemaining => &mut config.laps_remaining,
            Self::FuelToAdd => &mut config.fuel_to_add,
            Self::AvgLapsLeft => &mut config.avg_laps_left,
            Self::PushLapsLeft => &mut config.push_laps_left,
            Self::LowLapsLeft => &mut config.low_laps_left,
            Self::MaxLapsLeft => &mut config.max_laps_left,
            Self::Relative => &mut config.relative.window,
            Self::Pedal => &mut config.pedal.window,
            Self::RadarLeft => &mut config.radar_left,
            Self::RadarRight => &mut config.radar_right,
        }
    }

    pub fn size(self) -> OverlaySize {
        match self {
            Self::LapsRemaining
            | Self::FuelToAdd
            | Self::AvgLapsLeft
            | Self::PushLapsLeft
            | Self::LowLapsLeft
            | Self::MaxLapsLeft => OverlaySize::FitContent,
            Self::Relative | Self::Pedal | Self::RadarLeft | Self::RadarRight => {
                OverlaySize::FromConfig
            }
        }
    }
}

/// The view of one overlay window.
pub struct OverlayView {
    kind: OverlayKind,
    model: Entity<AppModel>,
    focus: FocusHandle,
    /// The resize that the grip does while the left mouse button is down.
    grip_resize: Option<GripResize>,
}

impl OverlayView {
    pub fn new(kind: OverlayKind, model: Entity<AppModel>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            kind,
            model,
            focus: cx.focus_handle(),
            grip_resize: None,
        }
    }
}

impl Render for OverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let config = &model.config;
        let locked = config.locked;
        let now = cx.background_executor().now();
        let content = {
            let state = model.state.lock().unwrap();
            if state.connected {
                let height = f32::from(window.viewport_size().height);
                let content = render_content(self.kind, &state, config, height, now);
                match self.kind.size() {
                    OverlaySize::FitContent => fit_window_to(content),
                    OverlaySize::FromConfig => content,
                }
            } else {
                render_no_data(self.kind)
            }
        };
        let kind = self.kind;
        let close_model = self.model.clone();

        div()
            .id("overlay")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .font_family(ui::ui_family())
            .text_color(WHITE)
            .child(content)
            // On Windows, `Window::start_window_move` does nothing. A drag area is a title bar for
            // the hit test, and Windows moves the window. The position is read back from the
            // window bounds while the overlays are unlocked.
            .when(!locked, |this| {
                this.window_control_area(WindowControlArea::Drag)
            })
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    close_model.update(cx, |model, cx| model.set_overlay_enabled(kind, false, cx));
                }
            })
            .when(!locked && kind.size() == OverlaySize::FromConfig, |this| {
                this.child(
                    div()
                        .id("resize-grip")
                        .absolute()
                        .bottom_0()
                        .right_0()
                        .size(px(RESIZE_GRIP_SIZE))
                        .bg(WHITE.faded(0.3))
                        // The grip hides the drag area below it from the hit test.
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.grip_resize =
                                    Some(GripResize::new(window.viewport_size(), event.position));
                                cx.notify();
                            }),
                        ),
                )
            })
            .when_some(self.grip_resize, |this, resize| {
                this.child(resize_listeners(resize, cx))
            })
    }
}

/// A resize with the grip.
///
/// On Windows, `Window::start_window_resize` does nothing. Thus the overlay calculates the new
/// size from the mouse position. The window keeps its top-left corner, so a window-relative
/// mouse position stays correct while the window changes size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GripResize {
    /// The window size minus the mouse position when the left mouse button went down.
    offset: Size<Pixels>,
}

impl GripResize {
    fn new(window_size: Size<Pixels>, mouse: Point<Pixels>) -> Self {
        Self {
            offset: size(window_size.width - mouse.x, window_size.height - mouse.y),
        }
    }

    /// The window size for a mouse position, not smaller than [`MIN_OVERLAY_SIZE`].
    fn window_size(self, mouse: Point<Pixels>) -> Size<Pixels> {
        size(
            (mouse.x + self.offset.width).max(px(MIN_OVERLAY_SIZE.0)),
            (mouse.y + self.offset.height).max(px(MIN_OVERLAY_SIZE.1)),
        )
    }
}

/// Puts the content at its own size in the top-left corner, and resizes the window to it.
///
/// All text in the content must be `whitespace_nowrap`. Otherwise a window that is too narrow
/// wraps the text, and the content does not get wider.
fn fit_window_to(content: AnyElement) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_start()
        .child(
            div().flex_none().relative().child(content).child(
                canvas(
                    |bounds, window, _| {
                        if let Some(size) = fit_window_size(bounds.size, window.viewport_size()) {
                            window.resize(size);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            ),
        )
        .into_any_element()
}

/// The window size for content of `content_size`, or `None` when the window has that size.
///
/// The window size is in whole device pixels, so it can differ from the content size by less
/// than 1 px. A resize for that difference occurs on each frame, and the window blinks.
fn fit_window_size(content_size: Size<Pixels>, viewport: Size<Pixels>) -> Option<Size<Pixels>> {
    let target = size(content_size.width.ceil(), content_size.height.ceil());
    let fits = (target.width - viewport.width).abs() <= px(1.0)
        && (target.height - viewport.height).abs() <= px(1.0);
    (!fits).then_some(target)
}

/// An empty element that follows the mouse in all of the window while the grip resizes it.
///
/// The listeners of an element get a mouse move only while the mouse is over it. While the window
/// grows, the mouse is often outside of the grip and outside of the window.
fn resize_listeners(resize: GripResize, cx: &mut Context<OverlayView>) -> impl IntoElement {
    let view = cx.entity().downgrade();
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && event.pressed_button == Some(MouseButton::Left)
                {
                    window.resize(resize.window_size(event.position));
                }
            });
            let view = view.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    let _ = view.update(cx, |this, cx| {
                        this.grip_resize = None;
                        cx.notify();
                    });
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// The content of each unlocked overlay while no sender is connected. The last values are old, and the driver
/// could take them for live ones.
fn render_no_data(kind: OverlayKind) -> AnyElement {
    div()
        .size_full()
        .p(px(1.0))
        .child(
            ui::frame(
                ui::overlay_card_background(),
                Some((2.0, PANEL_BORDER_COLOR)),
                4.0,
            )
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .child(text(kind.title(), 12.0, GRAY))
            .child(text("No data", 14.0, CAUTION_TEXT_COLOR)),
        )
        .into_any_element()
}

/// `height` is the height of the window.
fn render_content(
    kind: OverlayKind,
    state: &AppState,
    config: &OverlayConfig,
    height: f32,
    now: Instant,
) -> AnyElement {
    let extra_liters = config.extra_liters;
    let total_laps = state.get_effective_total_laps();
    match kind {
        OverlayKind::LapsRemaining => render_laps_remaining(state).into_any_element(),
        OverlayKind::FuelToAdd => {
            render_fuel_to_add(state, extra_liters, config.fuel_tank_pct).into_any_element()
        }
        OverlayKind::AvgLapsLeft => render_laps_left(
            state,
            "LAPS LEFT (AVG)",
            state.avg_fuel_pct_of_total(total_laps),
            AVG_COLOR,
            extra_liters,
        ),
        OverlayKind::PushLapsLeft => render_laps_left(
            state,
            "LAPS LEFT (PUSH)",
            state.avg_fuel_push_pct_of_total(total_laps),
            PUSH_COLOR,
            extra_liters,
        ),
        OverlayKind::LowLapsLeft => render_laps_left(
            state,
            "LAPS LEFT (LOW)",
            state.avg_fuel_low_pct_of_total(total_laps),
            LOW_COLOR,
            extra_liters,
        ),
        OverlayKind::MaxLapsLeft => render_laps_left(
            state,
            "LAPS LEFT (MAX)",
            state.max_fuel_usage(),
            MAX_COLOR,
            extra_liters,
        ),
        OverlayKind::Relative => {
            render_relative(state, &config.relative, height).into_any_element()
        }
        OverlayKind::Pedal => {
            render_pedal(state, config.pedal.history_seconds, now).into_any_element()
        }
        OverlayKind::RadarLeft => render_radar(
            analyze_radar(state, config.radar.fallback_car_length_m).0,
            &config.radar,
        ),
        OverlayKind::RadarRight => render_radar(
            analyze_radar(state, config.radar.fallback_car_length_m).1,
            &config.radar,
        ),
    }
}

/// The title of the Laps Remaining card, with the laps down if the car is lapped.
fn laps_remaining_title(laps_down: i32) -> String {
    match laps_down {
        0 => "LAPS REMAINING".to_string(),
        1 => "LAPS REMAINING (1 LAP DOWN)".to_string(),
        laps => format!("LAPS REMAINING ({laps} LAPS DOWN)"),
    }
}

/// The laps to go and the total laps. A timed race on a short oval can have more than 1000 laps, and
/// then the card has space for only one decimal.
fn laps_remaining_value(remaining: f32, total_laps: i32) -> String {
    let decimals = if total_laps >= 1000 { 1 } else { 2 };
    format!("{remaining:.decimals$} / {total_laps}")
}

const LAP_PROGRESS_BAR_COLOR: Color = Color::rgb(100, 150, 255);

fn render_laps_remaining(state: &AppState) -> impl IntoElement {
    let total_laps = state.get_effective_total_laps();
    // The lap number is 0 before the race starts, so the lap position can be negative.
    let remaining = state.laps_to_go().min(total_laps as f32);
    let value = if state.frame_count > 0 {
        laps_remaining_value(remaining, total_laps)
    } else {
        "-".to_string()
    };
    let progress = state.lap_progress();
    div().p(px(1.0)).child(cards::render_metric_card(
        &laps_remaining_title(state.laps_down),
        value,
        WHITE,
        Some((
            progress,
            format!("Lap {:.0}%", progress * 100.0),
            LAP_PROGRESS_BAR_COLOR,
        )),
    ))
}

fn render_fuel_to_add(
    state: &AppState,
    extra_liters: f32,
    fuel_tank_pct: Option<f32>,
) -> impl IntoElement {
    let fuel_capacity =
        checking_fuel::get_effective_fuel_capacity(state.get_fuel_capacity(), fuel_tank_pct);
    let analysis = crate::strategy::analyze(state, extra_liters, fuel_capacity);
    let rates = CardRate::from_analysis(&analysis);
    div()
        .p(px(1.0))
        .flex()
        .flex_col()
        .gap(px(LAP_FUEL_CARD_GAP))
        .child(cards::render_fuel_to_add_card(
            state.latest_frame.pit_sv_fuel,
            state.latest_frame.fuel_level,
            fuel_capacity,
            &rates,
        ))
        .child(render_lap_fuel_card(state))
}

/// One LAPS LEFT overlay. The four strategies use it.
fn render_laps_left(
    state: &AppState,
    label: &str,
    fuel_per_lap: Option<f32>,
    color: Color,
    extra_liters: f32,
) -> AnyElement {
    let laps = fuel_per_lap.map(|rate| state.laps_remaining(rate));
    let margin = fuel_per_lap.map(|rate| state.calculate_fuel_margin(rate, extra_liters).1);
    div()
        .p(px(1.0))
        .child(cards::render_laps_left_overlay_card(
            label,
            laps,
            cards::laps_left_overlay_status(margin),
            color,
        ))
        .into_any_element()
}

/// One row of the relative overlay: a driver, the time gap to the player and the lap difference.
struct RelativeRow<'a> {
    driver: &'a DriverInfo,
    time_delta: Option<f32>,
    lap_diff: i32,
}

/// The drivers near the player, with the cars in front at the top. Returns the first drivers by
/// track position when the player is not in the list.
fn relative_rows<'a>(state: &'a AppState, num_positions: usize) -> Vec<RelativeRow<'a>> {
    let frame = &state.latest_frame;
    let Some(player) = frame
        .drivers
        .iter()
        .find(|d| d.car_idx == frame.player_car_idx)
    else {
        return sorted_by_track_position(&frame.drivers)
            .into_iter()
            .take(num_positions)
            .map(|driver| RelativeRow {
                driver,
                time_delta: None,
                lap_diff: 0,
            })
            .collect();
    };

    // The relative position uses only lap_dist_pct and not the lap number, because the relative
    // view shows the cars that are near on the track, on all laps.
    let mut rows: Vec<_> = frame
        .drivers
        .iter()
        .map(|driver| {
            let gap = relative_gap(player, driver);
            RelativeRow {
                driver,
                time_delta: Some(gap.time_delta),
                lap_diff: gap.lap_diff,
            }
        })
        .collect();
    let gap_to_player = |row: &RelativeRow| row.time_delta.unwrap_or_default();
    rows.sort_by(|a, b| gap_to_player(a).total_cmp(&gap_to_player(b)));

    let player_position = rows
        .iter()
        .position(|r| r.driver.car_idx == frame.player_car_idx)
        .unwrap_or(0);
    let (start, end) = relative_window(player_position, rows.len(), num_positions);
    let mut shown: Vec<_> = rows.drain(start..end).collect();
    shown.reverse();
    shown
}

/// The index range of the rows to show around the player: `num_positions` rows in total, with the
/// larger half in front.
pub fn relative_window(player_position: usize, len: usize, num_positions: usize) -> (usize, usize) {
    let num_ahead = (num_positions / 2).max(1);
    let num_behind = num_positions.saturating_sub(num_ahead + 1);
    let start = player_position.saturating_sub(num_behind);
    let end = (player_position + num_ahead + 1).min(len);
    (start.min(end), end)
}

/// The number of driver rows that fit in a relative overlay of this height, at least 1. Without this
/// limit, the bottom of the window cuts off the cars behind the player.
fn relative_rows_that_fit(height: f32, has_minimap: bool) -> usize {
    let minimap = if has_minimap {
        MINIMAP_HEIGHT + MINIMAP_GAP
    } else {
        0.0
    };
    let above_rows = RELATIVE_HEADING_HEIGHT + RELATIVE_HEADING_GAP + minimap;
    let space = height - 2.0 * RELATIVE_CARD_EDGE - above_rows;
    // The last row needs no gap below it.
    let rows = (space + DRIVER_ROW_GAP) / (DRIVER_ROW_HEIGHT + DRIVER_ROW_GAP);
    (rows as usize).max(1)
}

/// The drivers sorted by lap and then by lap distance, the leader first.
fn sorted_by_track_position(drivers: &[DriverInfo]) -> Vec<&DriverInfo> {
    let mut sorted: Vec<_> = drivers.iter().collect();
    sorted.sort_by(|a, b| {
        b.lap
            .cmp(&a.lap)
            .then(b.lap_dist_pct.total_cmp(&a.lap_dist_pct))
    });
    sorted
}

fn render_relative(
    state: &AppState,
    config: &RelativeOverlayConfig,
    height: f32,
) -> impl IntoElement {
    let frame = &state.latest_frame;
    let player_idx = frame.player_car_idx;
    let has_player = frame.drivers.iter().any(|d| d.car_idx == player_idx);
    let has_minimap = config.show_minimap && has_player;
    let num_positions = config
        .num_positions
        .min(relative_rows_that_fit(height, has_minimap));
    let rows = relative_rows(state, num_positions);

    let minimap = has_minimap.then(|| {
        let positions: Vec<MinimapCar> =
            minimap_cars(&frame.drivers, player_idx, &config.minimap_mode);
        div()
            .h(px(MINIMAP_HEIGHT))
            .flex_none()
            .w_full()
            .mb(px(MINIMAP_GAP))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        paint_minimap(&mut Painter::new(window, cx), edges(bounds), &positions)
                    },
                )
                .size_full(),
            )
    });

    div().size_full().p(px(1.0)).child(
        ui::frame(
            ui::overlay_card_background(),
            Some((2.0, PANEL_BORDER_COLOR)),
            12.0,
        )
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            ui::heading("RELATIVE", 16.0, LIGHT_GRAY)
                .h(px(RELATIVE_HEADING_HEIGHT))
                .flex_none()
                .line_height(px(RELATIVE_HEADING_HEIGHT))
                .mb(px(RELATIVE_HEADING_GAP)),
        )
        .children(minimap)
        .when(rows.is_empty(), |card| {
            card.child(text("Waiting for driver data", 12.0, GRAY))
        })
        .children(
            rows.iter()
                .map(|row| render_driver_row(row, player_idx, config, state)),
        ),
    )
}

/// The kind of a car on the minimap, which sets its color and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinimapRole {
    Player,
    Leader,
    InPit,
    Other,
}

/// One car on the minimap. `position` is from -0.5 (left end) to 0.5 (right end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapCar {
    pub position: f32,
    pub role: MinimapRole,
}

/// The minimap positions. In relative mode the player is in the center. In absolute mode the
/// start/finish line is in the center.
pub fn minimap_cars(
    drivers: &[DriverInfo],
    player_idx: i32,
    mode: &MinimapMode,
) -> Vec<MinimapCar> {
    let sorted = sorted_by_track_position(drivers);
    let leader_idx = drivers
        .iter()
        .find(|d| d.position == 1)
        .or_else(|| sorted.iter().copied().find(|d| d.is_pace_car == 0))
        .map(|d| d.car_idx);
    let player_pos = drivers
        .iter()
        .find(|d| d.car_idx == player_idx)
        .map_or(0.0, |d| d.lap_dist_pct % 1.0);
    sorted
        .iter()
        .map(|driver| {
            let pos = driver.lap_dist_pct % 1.0;
            let position = match mode {
                MinimapMode::Relative => {
                    let mut relative = pos - player_pos;
                    if relative > 0.5 {
                        relative -= 1.0;
                    } else if relative < -0.5 {
                        relative += 1.0;
                    }
                    relative
                }
                MinimapMode::Absolute => pos - 0.5,
            };
            let role = if driver.car_idx == player_idx {
                MinimapRole::Player
            } else if Some(driver.car_idx) == leader_idx {
                MinimapRole::Leader
            } else if driver.on_pit_road == 1 {
                MinimapRole::InPit
            } else {
                MinimapRole::Other
            };
            MinimapCar { position, role }
        })
        .collect()
}

fn paint_minimap(
    painter: &mut Painter,
    (left, top, right, bottom): (f32, f32, f32, f32),
    cars: &[MinimapCar],
) {
    painter.rect_filled(
        rect(left, top, right, bottom),
        4.0,
        Color::rgb(15, 20, 25).faded(ui::OVERLAY_CARD_OPACITY),
    );
    let track_y = (top + bottom) / 2.0;
    let line_start = left + 10.0;
    let line_end = right - 10.0;
    let center = (left + right) / 2.0;
    painter.line(
        pt(line_start, track_y),
        pt(line_end, track_y),
        3.0,
        Color::gray(60),
    );
    for car in cars {
        let x = center + car.position * (line_end - line_start);
        if x < line_start || x > line_end {
            continue;
        }
        let (color, radius) = match car.role {
            MinimapRole::Player => (Color::rgb(100, 200, 255), 8.0),
            MinimapRole::Leader => (Color::rgb(50, 255, 50), 8.0),
            MinimapRole::InPit => (Color::rgb(255, 200, 50), 6.0),
            MinimapRole::Other => (Color::gray(200), 6.0),
        };
        painter.circle(pt(x, track_y), radius, color, None);
    }
}

/// The overall position text of a driver row. iRacing gives position 0 to a car that has no
/// position yet, and to the pace car.
fn position_text(position: i32) -> String {
    if position > 0 {
        format!("P{position}")
    } else {
        "-".to_string()
    }
}

/// The time gap text of a driver row. The player row and rows without a gap are blank.
pub fn time_gap_text(delta: Option<f32>, is_player: bool) -> String {
    match delta {
        Some(d) if !is_player && d > 0.01 => format!("+{:.2}", d.abs()),
        Some(d) if !is_player && d < -0.01 => format!("-{:.2}", d.abs()),
        Some(_) if !is_player => "0.00".to_string(),
        _ => String::new(),
    }
}

/// How a driver row stands out: the player, a listed driver or the lap difference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowHighlight {
    Player,
    Warning,
    Buddy,
    LappedDown,
    Lapping,
    Normal,
}

impl RowHighlight {
    pub fn of(is_player: bool, is_warning: bool, is_buddy: bool, lap_diff: i32) -> Self {
        if is_player {
            Self::Player
        } else if is_warning {
            Self::Warning
        } else if is_buddy {
            Self::Buddy
        } else if lap_diff <= -1 {
            Self::LappedDown
        } else if lap_diff >= 1 {
            Self::Lapping
        } else {
            Self::Normal
        }
    }

    fn background(self) -> Color {
        match self {
            Self::Player => Color::rgb(40, 60, 80),
            Self::Warning => Color::rgb(80, 30, 30),
            Self::Buddy => Color::rgb(60, 80, 40),
            Self::LappedDown => Color::rgb(50, 30, 30),
            Self::Lapping => Color::rgb(30, 40, 50),
            Self::Normal => Color::rgb(30, 35, 40),
        }
    }

    fn border(self) -> (f32, Color) {
        match self {
            Self::Player => (1.0, Color::rgb(100, 150, 200)),
            Self::Warning => (2.0, Color::rgb(255, 80, 80)),
            Self::Buddy => (1.0, Color::rgb(100, 200, 100)),
            Self::LappedDown => (1.0, Color::rgb(150, 60, 60)),
            Self::Lapping => (1.0, Color::rgb(60, 100, 150)),
            Self::Normal => (1.0, Color::rgb(50, 55, 60)),
        }
    }
}

fn render_driver_row(
    row: &RelativeRow,
    player_idx: i32,
    config: &RelativeOverlayConfig,
    state: &AppState,
) -> impl IntoElement {
    let driver = row.driver;
    let name = driver.get_user_name();
    let is_player = driver.car_idx == player_idx;
    let is_warning = config.warning_list.contains(&name);
    let highlight = RowHighlight::of(
        is_player,
        is_warning,
        config.buddy_list.contains(&name),
        row.lap_diff,
    );

    let time_color = match row.time_delta {
        Some(d) if d > 0.01 => Color::rgb(100, 255, 100),
        Some(d) if d < -0.01 => Color::rgb(255, 100, 100),
        _ => GRAY,
    };
    let name_color = match highlight {
        RowHighlight::Player => Color::rgb(150, 200, 255),
        RowHighlight::Warning => Color::rgb(255, 150, 150),
        _ => LIGHT_GRAY,
    };
    let pit_count = state.get_pit_stop_count(driver.car_idx);
    let cell = |width: f32, content: gpui::Div| div().w(px(width)).flex_none().child(content);

    ui::frame(
        highlight.background().faded(OVERLAY_CARD_OPACITY),
        Some(highlight.border()),
        4.0,
    )
    .mb(px(DRIVER_ROW_GAP))
    .flex()
    .flex_none()
    .items_center()
    .gap(px(4.0))
    .h(px(DRIVER_ROW_HEIGHT))
    .child(cell(
        30.0,
        ui::heading(position_text(driver.position), 14.0, WHITE),
    ))
    .child(cell(
        35.0,
        ui::heading(format!("#{}", driver.get_car_number()), 10.0, WHITE),
    ))
    .when(is_warning, |row| {
        row.child(text("⚠", 14.0, Color::rgb(255, 200, 0)))
    })
    .child(
        div()
            .flex_1()
            .min_w_0()
            .child(text(name, 10.0, name_color).truncate()),
    )
    .child(cell(
        50.0,
        text(driver.get_license_string(), 12.0, Color::rgb(150, 200, 150)),
    ))
    .child(cell(
        45.0,
        text(driver.irating.to_string(), 12.0, Color::rgb(200, 200, 100)),
    ))
    // `L` is the number of laps since the last stop, and `S` is the number of stops. A car on pit
    // road has no laps since the last stop, so the two values use one column.
    .child(cell(
        28.0,
        if driver.on_pit_road == 1 {
            ui::heading("PIT", 12.0, Color::rgb(255, 200, 50))
        } else if driver.laps_since_pit > 0 {
            text(format!("L{}", driver.laps_since_pit), 12.0, GRAY)
        } else {
            div()
        },
    ))
    .child(cell(
        25.0,
        ui::heading(
            if pit_count > 0 {
                format!("S{pit_count}")
            } else {
                String::new()
            },
            12.0,
            Color::rgb(150, 150, 255),
        ),
    ))
    .child(cell(
        50.0,
        num(time_gap_text(row.time_delta, is_player), 12.0, time_color)
            .font_weight(FontWeight::BOLD)
            .whitespace_nowrap(),
    ))
}

fn render_pedal(state: &AppState, history_seconds: f32, now: Instant) -> impl IntoElement {
    // (age in seconds, throttle, brake, clutch) of each sample in the shown time, oldest first.
    let samples: Vec<(f32, f32, f32, f32)> = state
        .input_history
        .iter()
        .map(|s| {
            (
                now.duration_since(s.timestamp).as_secs_f32(),
                s.throttle,
                s.brake,
                s.clutch,
            )
        })
        .filter(|(age, ..)| *age <= history_seconds)
        .collect();
    div().size_full().p(px(1.0)).child(
        ui::frame(
            ui::overlay_card_background(),
            Some((2.0, PANEL_BORDER_COLOR)),
            12.0,
        )
        .size_full()
        .child(
            div().size_full().child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        paint_input_history(
                            &mut Painter::new(window, cx),
                            edges(bounds),
                            &samples,
                            history_seconds,
                        )
                    },
                )
                .size_full(),
            ),
        ),
    )
}

/// The time without samples after which the pedal graph starts a new line.
const MAX_SAMPLE_GAP_SECONDS: f32 = 1.0;

const THROTTLE_COLOR: Color = Color::rgb(100, 255, 100);
const BRAKE_COLOR: Color = Color::rgb(255, 100, 100);
const CLUTCH_COLOR: Color = Color::rgb(100, 150, 255);

/// The x position of a sample of `age` seconds, from 0.0 at `history_seconds` ago to 1.0 now.
pub fn history_fraction(age: f32, history_seconds: f32) -> f32 {
    if history_seconds <= 0.0 {
        return 1.0;
    }
    1.0 - (age / history_seconds).clamp(0.0, 1.0)
}

fn paint_input_history(
    painter: &mut Painter,
    (left, top, right, bottom): (f32, f32, f32, f32),
    samples: &[(f32, f32, f32, f32)],
    history_seconds: f32,
) {
    let (width, height) = (right - left, bottom - top);
    painter.rect_filled(
        rect(left, top, right, bottom),
        4.0,
        Color::rgb(15, 20, 25).faded(ui::OVERLAY_CARD_OPACITY),
    );
    for i in 0..=4 {
        let y = bottom - height * i as f32 / 4.0;
        painter.line(pt(left, y), pt(right, y), 1.0, Color::gray(40));
        // The top label is below its line, so that it stays in the graph.
        let anchor = if i == 4 {
            Anchor::LeftTop
        } else {
            Anchor::LeftBottom
        };
        painter.text(
            pt(left + 2.0, y),
            anchor,
            format!("{}%", i * 25),
            10.0,
            GRAY,
        );
    }
    if samples.is_empty() {
        painter.text(
            pt(left + width / 2.0, top + height / 2.0),
            Anchor::CenterCenter,
            "No input data",
            14.0,
            GRAY,
        );
        return;
    }
    painter.text(
        pt(left + 30.0, bottom),
        Anchor::LeftBottom,
        format!("{history_seconds:.0} s ago"),
        10.0,
        GRAY,
    );
    painter.text(
        pt(right - 5.0, bottom),
        Anchor::RightBottom,
        "now",
        10.0,
        GRAY,
    );
    if samples.len() < 2 {
        return;
    }

    let to_point = |age: f32, value: f32| {
        pt(
            left + width * history_fraction(age, history_seconds),
            bottom - height * value,
        )
    };
    // A line across the time without a connection would show inputs that did not occur.
    for run in samples.chunk_by(|older, newer| older.0 - newer.0 < MAX_SAMPLE_GAP_SECONDS) {
        let line = |select: fn(&(f32, f32, f32, f32)) -> f32| -> Vec<_> {
            run.iter().map(|s| to_point(s.0, select(s))).collect()
        };
        painter.polyline(&line(|s| s.1), 2.0, THROTTLE_COLOR);
        painter.polyline(&line(|s| s.2), 2.0, BRAKE_COLOR);
        painter.polyline(&line(|s| s.3), 2.0, CLUTCH_COLOR);
    }

    let legend_y = top + 2.0;
    painter.text(
        pt(left + 40.0, legend_y),
        Anchor::LeftTop,
        "Throttle",
        11.0,
        THROTTLE_COLOR,
    );
    painter.text(
        pt(left + 100.0, legend_y),
        Anchor::LeftTop,
        "Brake",
        11.0,
        BRAKE_COLOR,
    );
    painter.text(
        pt(left + 145.0, legend_y),
        Anchor::LeftTop,
        "Clutch",
        11.0,
        CLUTCH_COLOR,
    );
}

/// One radar side: a vertical strip for `range_m` in front and behind, with a bar at the position of
/// the car alongside. The strip is empty when no car is alongside.
fn render_radar(target: Option<RadarTarget>, config: &RadarOverlayConfig) -> AnyElement {
    let range_m = config.range_m;
    div()
        .size_full()
        .p(px(1.0))
        .child(
            ui::frame(
                ui::overlay_card_background(),
                Some((2.0, PANEL_BORDER_COLOR)),
                12.0,
            )
            .size_full()
            .flex()
            .justify_center()
            .child(
                div().w(px(RADAR_STRIP_WIDTH)).h_full().child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            paint_radar_strip(
                                &mut Painter::new(window, cx),
                                edges(bounds),
                                target,
                                range_m,
                            )
                        },
                    )
                    .size_full(),
                ),
            ),
        )
        .into_any_element()
}

fn paint_radar_strip(
    painter: &mut Painter,
    (left, top, right, bottom): (f32, f32, f32, f32),
    target: Option<RadarTarget>,
    range_m: f32,
) {
    let strip = rect(left, top, right, bottom);
    painter.rect_filled(strip, 4.0, Color::gray(30));
    let mid_y = (top + bottom) / 2.0;
    painter.line(pt(left, mid_y), pt(right, mid_y), 1.0, Color::gray(90));
    if let Some((target, (bar_top, bar_bottom))) =
        target.and_then(|t| bar_bounds_px(&t, range_m, bottom - top).map(|b| (t, b)))
    {
        let color = if target.count > 1 {
            Color::rgb(255, 120, 0) // Orange: two cars on this side.
        } else {
            Color::rgb(255, 220, 0) // Yellow: one car.
        };
        painter.rect_filled(
            rect(left + 2.0, top + bar_top, right - 2.0, top + bar_bottom),
            3.0,
            color,
        );
    }
    painter.rect_stroke(strip, 4.0, 2.0, Color::gray(100));
}

fn strategy_color(strategy: Strategy) -> Color {
    match strategy {
        Strategy::Low => LOW_COLOR,
        Strategy::Avg => AVG_COLOR,
        Strategy::Push => PUSH_COLOR,
        Strategy::Max => MAX_COLOR,
    }
}

/// The fuel that the last lap used, on a scale with the LOW, AVG, PUSH and MAX rates. The dot has
/// the color of the nearest rate. A short line shows each lap that counts toward the strategy, from
/// dim, the oldest, to bright, the newest. Only the two ends of the scale show as text.
fn render_lap_fuel_card(state: &AppState) -> impl IntoElement {
    let view = analyze_lap_fuel(&state.lap_snapshots, &strategy_lap_fuel(state));
    ui::frame(
        ui::overlay_card_background(),
        Some((2.0, CARD_BORDER_COLOR)),
        0.0,
    )
    .px(px(FUEL_TO_ADD_CARD_MARGIN_X))
    .py(px(LAP_FUEL_CARD_MARGIN_Y))
    .child(
        div()
            .w(px(FUEL_TO_ADD_CARD_WIDTH))
            .h(px(LAP_FUEL_SCALE_HEIGHT))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        paint_lap_fuel_scale(
                            &mut Painter::new(window, cx),
                            edges(bounds),
                            view.as_ref(),
                        )
                    },
                )
                .size_full(),
            ),
    )
}

fn paint_lap_fuel_scale(
    painter: &mut Painter,
    (left, top, right, _bottom): (f32, f32, f32, f32),
    view: Option<&LapFuelView>,
) {
    let tick_top = top + LAP_FUEL_LABEL_ROW;
    let tick_bottom = tick_top + LAP_FUEL_TICK_HEIGHT;
    let axis_y = 0.5 * (tick_top + tick_bottom);
    painter.line(pt(left, axis_y), pt(right, axis_y), 1.0, Color::gray(90));

    let Some(view) = view else {
        return;
    };

    // The dot can be at an end of the scale, so keep it inside the overlay.
    let x0 = left + LAP_FUEL_DOT_RADIUS;
    let width = right - left - 2.0 * LAP_FUEL_DOT_RADIUS;
    let x_of = |value: f32| x0 + view.scale.fraction(value) * width;

    painter.text(
        pt(left, top),
        Anchor::LeftTop,
        format!("{:.3}", view.scale.min),
        11.0,
        GRAY,
    );
    painter.text(
        pt(right, top),
        Anchor::RightTop,
        format!("{:.3}", view.scale.max),
        11.0,
        GRAY,
    );

    // The strategy laps are shorter and thinner than the rate ticks. The oldest lap is first, so
    // that the newer lines are on top.
    for lap in &view.strategy_laps {
        let color = lap
            .strategy
            .map_or(GRAY, strategy_color)
            .faded(lap.brightness);
        let x = x_of(lap.fuel_used);
        painter.line(pt(x, tick_top + 8.0), pt(x, tick_bottom - 8.0), 2.0, color);
    }
    for (strategy, rate) in Strategy::ALL.into_iter().zip(view.rates) {
        if let Some(rate) = rate {
            let x = x_of(rate);
            painter.line(
                pt(x, tick_top),
                pt(x, tick_bottom),
                3.0,
                strategy_color(strategy),
            );
        }
    }
    let last = view.last_lap;
    painter.circle(
        pt(x_of(last.fuel_used), axis_y),
        LAP_FUEL_DOT_RADIUS,
        last.strategy.map_or(GRAY, strategy_color),
        Some((1.5, WHITE)),
    );
}

#[cfg(test)]
mod tests {
    use bolero::check;

    use super::*;
    use crate::testing::floats;

    #[test]
    fn grip_resize_keeps_the_mouse_offset() {
        // The mouse went down 4 px inside the bottom-right corner of a 300x200 window.
        let resize = GripResize::new(size(px(300.0), px(200.0)), Point::new(px(296.0), px(196.0)));
        assert_eq!(
            resize.window_size(Point::new(px(396.0), px(246.0))),
            size(px(400.0), px(250.0))
        );
        assert_eq!(
            resize.window_size(Point::new(px(296.0), px(196.0))),
            size(px(300.0), px(200.0))
        );
    }

    #[test]
    fn grip_resize_stops_at_the_minimum_size() {
        let resize = GripResize::new(size(px(300.0), px(200.0)), Point::new(px(296.0), px(196.0)));
        assert_eq!(
            resize.window_size(Point::new(px(-50.0), px(10.0))),
            size(px(MIN_OVERLAY_SIZE.0), px(MIN_OVERLAY_SIZE.1))
        );
    }

    #[test]
    fn every_kind_has_its_own_config() {
        let mut config = OverlayConfig::default();
        for (i, kind) in OverlayKind::ALL.iter().enumerate() {
            kind.window_config_mut(&mut config).x = i as f32;
        }
        for (i, kind) in OverlayKind::ALL.iter().enumerate() {
            assert_eq!(kind.window_config(&config).x, i as f32, "{kind:?}");
        }
    }

    #[test]
    fn fit_window_size_rounds_the_content_size_up() {
        assert_eq!(
            fit_window_size(size(px(287.3), px(133.6)), size(px(235.0), px(110.0))),
            Some(size(px(288.0), px(134.0)))
        );
    }

    #[test]
    fn fit_window_size_ignores_a_rounding_difference() {
        assert_eq!(
            fit_window_size(size(px(287.3), px(133.6)), size(px(287.33), px(133.33))),
            None
        );
        assert_eq!(
            fit_window_size(size(px(287.3), px(133.6)), size(px(290.0), px(134.0))),
            Some(size(px(288.0), px(134.0)))
        );
    }

    #[test]
    fn laps_remaining_title_shows_laps_down() {
        assert_eq!(laps_remaining_title(0), "LAPS REMAINING");
        assert_eq!(laps_remaining_title(1), "LAPS REMAINING (1 LAP DOWN)");
        assert_eq!(laps_remaining_title(2), "LAPS REMAINING (2 LAPS DOWN)");
    }

    #[test]
    fn laps_remaining_value_fits_the_card() {
        assert_eq!(laps_remaining_value(95.7, 200), "95.70 / 200");
        assert_eq!(laps_remaining_value(999.99, 999), "999.99 / 999");
        assert_eq!(laps_remaining_value(1871.04, 2000), "1871.0 / 2000");
    }

    #[test]
    fn the_default_relative_overlay_fits_its_rows() {
        let config = OverlayConfig::default().relative;
        assert_eq!(
            relative_rows_that_fit(config.window.height, true),
            config.num_positions
        );
        assert_eq!(relative_rows_that_fit(config.window.height, false), 8);
        assert_eq!(relative_rows_that_fit(20.0, true), 1);
    }

    #[test]
    fn position_text_is_a_dash_without_a_position() {
        assert_eq!(position_text(12), "P12");
        assert_eq!(position_text(0), "-");
    }

    #[test]
    fn minimap_leader_is_first_in_the_race_and_not_the_pace_car() {
        let mut pace_car =
            DriverInfo::new(9, "Pace Car", "0", "", 0).with_track_position(0, 20, 0.9);
        pace_car.is_pace_car = 1;
        let ahead = DriverInfo::new(1, "Ahead", "1", "", 0).with_track_position(2, 12, 0.5);
        let first = DriverInfo::new(2, "First", "2", "", 0).with_track_position(1, 12, 0.4);
        let player = DriverInfo::new(3, "Player", "3", "", 0).with_track_position(3, 11, 0.4);
        let leader_position = |drivers: &[DriverInfo]| {
            minimap_cars(drivers, 3, &MinimapMode::Absolute)
                .into_iter()
                .find(|car| car.role == MinimapRole::Leader)
                .map(|car| car.position + 0.5)
        };

        let cars = [pace_car.clone(), ahead.clone(), first, player.clone()];
        assert_eq!(leader_position(&cars), Some(0.4));
        // Before iRacing gives the positions, the leader is the car that drove farthest.
        let no_positions = [pace_car, ahead, player].map(|car| DriverInfo { position: 0, ..car });
        assert_eq!(leader_position(&no_positions), Some(0.5));
    }

    #[test]
    fn a_spectator_sees_no_more_cars_than_the_setting() {
        let mut state = AppState::new();
        state.latest_frame.player_car_idx = 99;
        state.latest_frame.drivers = (0..20)
            .map(|i| DriverInfo::new(i, "", "", "", 0).with_track_position(i + 1, 40 - i, 0.5))
            .collect();
        let shown: Vec<_> = relative_rows(&state, 7)
            .iter()
            .map(|row| row.driver.car_idx)
            .collect();
        assert_eq!(shown, [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn time_gap_text_formats_each_case() {
        assert_eq!(time_gap_text(Some(1.23456), false), "+1.23");
        assert_eq!(time_gap_text(Some(-0.5), false), "-0.50");
        assert_eq!(time_gap_text(Some(0.001), false), "0.00");
        assert_eq!(time_gap_text(Some(1.0), true), "");
        assert_eq!(time_gap_text(None, false), "");
    }

    #[test]
    fn row_highlight_follows_the_priority() {
        assert_eq!(RowHighlight::of(true, true, true, 2), RowHighlight::Player);
        assert_eq!(
            RowHighlight::of(false, true, true, 2),
            RowHighlight::Warning
        );
        assert_eq!(RowHighlight::of(false, false, true, 2), RowHighlight::Buddy);
        assert_eq!(
            RowHighlight::of(false, false, false, -1),
            RowHighlight::LappedDown
        );
        assert_eq!(
            RowHighlight::of(false, false, false, 1),
            RowHighlight::Lapping
        );
        assert_eq!(
            RowHighlight::of(false, false, false, 0),
            RowHighlight::Normal
        );
    }

    #[test]
    fn relative_window_centers_the_player() {
        // 7 positions: 3 ahead, the player and 3 behind.
        assert_eq!(relative_window(10, 20, 7), (7, 14));
        // Near the ends, the window is cut off.
        assert_eq!(relative_window(0, 20, 7), (0, 4));
        assert_eq!(relative_window(19, 20, 7), (16, 20));
    }

    #[test]
    fn history_fraction_puts_now_on_the_right() {
        assert_eq!(history_fraction(0.0, 20.0), 1.0);
        assert_eq!(history_fraction(20.0, 20.0), 0.0);
        assert_eq!(history_fraction(40.0, 20.0), 0.0);
        assert_eq!(history_fraction(5.0, 0.0), 1.0);
    }

    #[test]
    fn relative_window_is_a_valid_range() {
        check!()
            .with_generator((0usize..100, 0usize..100, 1usize..20))
            .cloned()
            .for_each(|(player, extra, n)| {
                let len = player + 1 + extra;
                let (start, end) = relative_window(player, len, n);
                assert!(start <= end && end <= len);
                assert!(start <= player && player < end);
                assert!(end - start <= n.max(2));
            });
    }

    #[test]
    fn history_fraction_stays_in_range() {
        check!()
            .with_generator((floats(-100.0f32, 100.0), floats(-10.0f32, 100.0)))
            .cloned()
            .for_each(|(age, seconds)| {
                assert!((0.0..=1.0).contains(&history_fraction(age, seconds)));
            });
    }
}
