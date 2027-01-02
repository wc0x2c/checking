//! The app model that all windows share, and the loop that keeps the overlay windows in step with
//! the config.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use checking_fuel::{AppState, ParseError, SenderState};
use gpui::{
    App, AppContext, AsyncApp, Bounds, Context, Entity, Pixels, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use update_informer::{Check as _, Version, registry};

use crate::config::OverlayConfig;
use crate::overlay::{OverlayKind, OverlaySize, OverlayView};
use crate::report::report;
use crate::weight_jacker::WeightJackerConfig;

/// Interval between two repaints. 30 FPS is fast enough for race data and uses less CPU than a
/// higher rate.
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

pub struct AppModel {
    pub state: Arc<Mutex<AppState>>,
    pub sender_state: Arc<Mutex<SenderState>>,
    /// The weight jacker settings that the input thread reads. The Options page writes them.
    weight_jacker_config: Arc<Mutex<WeightJackerConfig>>,
    pub config: OverlayConfig,
    /// The latest release on GitHub, if it is newer than this app.
    pub newer_version: Option<Version>,
    overlays: Vec<(OverlayKind, WindowHandle<OverlayView>)>,
    /// The size of each open overlay window after the last frame. It tells if the user changed the
    /// size on the Options page or with the resize corner.
    synced_sizes: Vec<(OverlayKind, (f32, f32))>,
    /// The overlays whose window is about to open. A window opens in a later frame.
    opening: Vec<OverlayKind>,
    geometry_save: SaveTimer,
}

impl AppModel {
    pub fn new(
        state: Arc<Mutex<AppState>>,
        sender_state: Arc<Mutex<SenderState>>,
        weight_jacker_config: Arc<Mutex<WeightJackerConfig>>,
        config: OverlayConfig,
    ) -> Self {
        Self {
            state,
            sender_state,
            weight_jacker_config,
            config,
            newer_version: None,
            overlays: Vec::new(),
            synced_sizes: Vec::new(),
            opening: Vec::new(),
            geometry_save: SaveTimer::default(),
        }
    }

    /// Changes the config, saves it and tells all windows.
    pub fn update_config(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut OverlayConfig),
    ) {
        change(&mut self.config);
        self.save(cx);
    }

    /// Saves the config, and gives the weight jacker settings to the input thread.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        *self.weight_jacker_config.lock().unwrap() = self.config.weight_jacker;
        self.geometry_save = SaveTimer::default();
        if let Err(e) = self.config.save(&OverlayConfig::config_path()) {
            let message = format!("Cannot save the settings: {e:#}");
            report(&self.state, ParseError::new("Config", "IO", message));
        }
        cx.notify();
    }

    /// Saves the overlay positions if they changed since the last save.
    pub fn save_pending(&mut self, cx: &mut Context<Self>) {
        if self.geometry_save.is_pending() {
            self.save(cx);
        }
    }

    pub fn set_overlay_enabled(
        &mut self,
        kind: OverlayKind,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.update_config(cx, |config| {
            kind.window_config_mut(config).enabled = enabled
        });
    }

    /// Locks or unlocks the overlay positions.
    pub fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.update_config(cx, |config| config.locked = locked);
    }

    /// Puts all overlays at their default positions and sizes, and keeps which ones are on. The
    /// open windows close, and the next frame opens them at the new positions.
    pub fn reset_positions(&mut self, cx: &mut Context<Self>) {
        let enabled: Vec<_> = OverlayKind::ALL
            .iter()
            .map(|kind| kind.window_config(&self.config).enabled)
            .collect();
        let mut fresh = OverlayConfig::default();
        for (kind, enabled) in OverlayKind::ALL.iter().zip(enabled) {
            kind.window_config_mut(&mut fresh).enabled = enabled;
        }
        // Only the window geometry resets. The other settings stay.
        for kind in OverlayKind::ALL {
            let window = kind.window_config(&fresh).clone();
            *kind.window_config_mut(&mut self.config) = window;
        }
        for (_, handle) in self.overlays.drain(..) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        self.save(cx);
    }
}

/// Delays the save of the overlay positions until the user stops moving an overlay. Without the
/// delay, the app would write the config file on each frame of the move.
#[derive(Debug, Default)]
struct SaveTimer {
    /// The number of frames since the last change, or `None` if there is nothing to save.
    frames_since_change: Option<u32>,
}

impl SaveTimer {
    /// About 0.5 s.
    const DELAY_FRAMES: u32 = 15;

    /// Counts one frame. Returns true if it is time to save.
    fn tick(&mut self, changed: bool) -> bool {
        self.frames_since_change = if changed {
            Some(0)
        } else {
            self.frames_since_change.map(|frames| frames + 1)
        };
        self.frames_since_change
            .is_some_and(|frames| frames >= Self::DELAY_FRAMES)
    }

    fn is_pending(&self) -> bool {
        self.frames_since_change.is_some()
    }
}

/// Starts the loop that repaints the windows and opens and closes the overlays.
pub fn start_frame_loop(model: &Entity<AppModel>, cx: &mut App) {
    let weak = model.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(FRAME_INTERVAL).await;
            let Some(model) = weak.upgrade() else { break };
            cx.update(|cx| sync_overlays(&model, cx));
            model.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

/// Looks for a newer release one time, if the user did not turn this off.
///
/// A failure goes only to the log, because the app also works without a network.
pub fn start_update_check(model: &Entity<AppModel>, cx: &mut App) {
    if !model.read(cx).config.check_for_updates {
        return;
    }
    let weak = model.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = cx
            .background_executor()
            .spawn(async {
                update_informer::new(
                    registry::GitHub,
                    "wc0x2c/checking",
                    env!("CARGO_PKG_VERSION"),
                )
                // With the default interval, the first check is one day after the first start.
                .interval(Duration::ZERO)
                .check_version()
                // The error of the crate cannot go to another thread.
                .map_err(|e| e.to_string())
            })
            .await;
        let Some(model) = weak.upgrade() else { return };
        match result {
            Ok(newer_version) => model.update(cx, |m, cx| {
                m.newer_version = newer_version;
                cx.notify();
            }),
            Err(e) => log::warn!("Cannot check for a new release: {e}"),
        }
    })
    .detach();
}

/// The window change that one overlay needs in this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAction {
    Open,
    Close,
    /// The window is open and stays open.
    Keep,
    /// The window is closed and stays closed.
    None,
}

/// Where the size of an open overlay comes from in this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeSource {
    /// The config changed (the Options page or a fixed size). The window gets the config size.
    Config,
    /// The user resized the window. The config gets the window size.
    Window,
    /// Nothing changed.
    Unchanged,
}

/// Compares the config size and the window size with the size after the last frame.
pub fn size_source(config: (f32, f32), window: (f32, f32), last: Option<(f32, f32)>) -> SizeSource {
    let same = |a, b| !differs(a, b);
    match last {
        _ if same(config, window) => SizeSource::Unchanged,
        Some(last) if !same(config, last) => SizeSource::Config,
        Some(_) => SizeSource::Window,
        // The first frame of a new window: the window opened with the config size.
        None => SizeSource::Config,
    }
}

/// Tells if two positions or sizes differ by more than the rounding to device pixels.
fn differs(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() > 0.5 || (a.1 - b.1).abs() > 0.5
}

/// Tells if an overlay that is on has a window. Without data, a locked overlay has none, so that it
/// does not cover the desktop. An unlocked one stays, so that the user can move it.
fn has_window(locked: bool, connected: bool) -> bool {
    connected || !locked
}

pub fn overlay_action(enabled: bool, open: bool) -> OverlayAction {
    match (enabled, open) {
        (true, false) => OverlayAction::Open,
        (false, true) => OverlayAction::Close,
        (true, true) => OverlayAction::Keep,
        (false, false) => OverlayAction::None,
    }
}

/// Opens the overlays that are on, closes the ones that are off, and reads the window positions
/// back into the config while the overlays are unlocked.
fn sync_overlays(model: &Entity<AppModel>, cx: &mut App) {
    let (config, mut overlays, synced_sizes, mut opening) = {
        let m = model.read(cx);
        (
            m.config.clone(),
            m.overlays.clone(),
            m.synced_sizes.clone(),
            m.opening.clone(),
        )
    };

    let has_window = {
        let state = model.read(cx).state.lock().unwrap();
        has_window(config.locked, state.connected)
    };

    // A window that the user closed outside the app has no view any more.
    let mut closed_outside = Vec::new();
    overlays.retain(|(kind, handle)| {
        let alive = handle.update(cx, |_, _, _| ()).is_ok();
        if !alive {
            closed_outside.push(*kind);
        }
        alive
    });

    let mut geometry = Vec::new();
    for kind in OverlayKind::ALL {
        let window_config = kind.window_config(&config);
        let index = overlays.iter().position(|(k, _)| *k == kind);
        match overlay_action(
            window_config.enabled && has_window && !closed_outside.contains(&kind),
            index.is_some(),
        ) {
            OverlayAction::Open if !opening.contains(&kind) => {
                opening.push(kind);
                open_overlay(kind, &config, model, cx);
            }
            OverlayAction::Open => {}
            OverlayAction::Close => {
                if let Some(i) = index {
                    let (_, handle) = overlays.remove(i);
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            }
            OverlayAction::Keep => {
                let handle = overlays[index.unwrap_or_default()].1;
                let config_size = (window_config.width, window_config.height);
                let last = synced_sizes
                    .iter()
                    .find(|(k, _)| *k == kind)
                    .map(|(_, s)| *s);
                let bounds = handle.update(cx, |_, window, _| {
                    let bounds = window.bounds();
                    let window_size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let source = size_source(config_size, window_size, last);
                    // Each resize on Windows is a `SetWindowPos` call, and the transparent window
                    // blinks. An overlay that fits its card resizes itself.
                    if source == SizeSource::Config && kind.size() == OverlaySize::FromConfig {
                        window.resize(size(px(config_size.0), px(config_size.1)));
                        Bounds {
                            size: size(px(config_size.0), px(config_size.1)),
                            ..bounds
                        }
                    } else {
                        bounds
                    }
                });
                if let Ok(bounds) = bounds {
                    geometry.push((kind, bounds));
                }
            }
            OverlayAction::None => {}
        }
    }

    model.update(cx, |m, cx| {
        m.overlays = overlays;
        m.opening = opening;
        for kind in &closed_outside {
            kind.window_config_mut(&mut m.config).enabled = false;
        }
        m.synced_sizes = geometry
            .iter()
            .map(|(kind, b)| (*kind, (f32::from(b.size.width), f32::from(b.size.height))))
            .collect();
        let locked = m.config.locked;
        let mut moved = false;
        for (kind, bounds) in geometry {
            let window = kind.window_config_mut(&mut m.config);
            let window_before = window.clone();
            // A locked overlay cannot move, so its saved position stays as it is.
            if !locked {
                window.x = f32::from(bounds.origin.x);
                window.y = f32::from(bounds.origin.y);
            }
            window.width = f32::from(bounds.size.width);
            window.height = f32::from(bounds.size.height);
            // An overlay that fits its card changes its size with the text, so its size does not
            // need a save.
            let resized = kind.size() == OverlaySize::FromConfig
                && differs(
                    (window.width, window.height),
                    (window_before.width, window_before.height),
                );
            moved |= !locked
                && (resized || differs((window.x, window.y), (window_before.x, window_before.y)));
        }
        if m.geometry_save.tick(moved) {
            m.save(cx);
        }
        if !closed_outside.is_empty() {
            m.save(cx);
        }
    });
}

/// Finds the display for a window whose saved position is `saved`. If no display is there, for
/// example because the user disconnected it, the window goes to its default position on the first
/// display.
///
/// On Windows, gpui needs the display. Without it, gpui moves a window that is not on the primary
/// display to the primary display.
fn place_window<Id: Copy>(
    saved: Bounds<Pixels>,
    default: Bounds<Pixels>,
    displays: &[(Id, Bounds<Pixels>)],
) -> (Option<Id>, Bounds<Pixels>) {
    let display_at = |window: Bounds<Pixels>| {
        displays
            .iter()
            .find(|(_, display)| display.contains(&window.center()))
            .map(|(id, _)| *id)
    };
    if let Some(id) = display_at(saved) {
        return (Some(id), saved);
    }
    if let Some(id) = display_at(default) {
        return (Some(id), default);
    }
    match displays.first() {
        Some((id, display)) => {
            let centered = Bounds::centered_at(display.center(), default.size);
            (Some(*id), centered)
        }
        None => (None, saved),
    }
}

/// Opens the window of an overlay. The window opens in a later frame, and then goes into the
/// list of open overlays.
fn open_overlay(kind: OverlayKind, config: &OverlayConfig, model: &Entity<AppModel>, cx: &mut App) {
    let window_config = kind.window_config(config);
    let defaults = OverlayConfig::default();
    let default_window = kind.window_config(&defaults);
    let window_size = size(px(window_config.width), px(window_config.height));
    let bounds = Bounds::new(point(px(window_config.x), px(window_config.y)), window_size);
    let default_bounds = Bounds::new(
        point(px(default_window.x), px(default_window.y)),
        window_size,
    );
    let displays: Vec<_> = cx
        .primary_display()
        .into_iter()
        .chain(cx.displays())
        .map(|display| (display.id(), display.bounds()))
        .collect();
    let (display_id, bounds) = place_window(bounds, default_bounds, &displays);
    let view_model = model.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            // A pop-up window is always on top, has no taskbar button and does not take the focus
            // from the game when it opens.
            kind: WindowKind::PopUp,
            focus: false,
            display_id,
            is_resizable: kind.size() == OverlaySize::FromConfig,
            ..Default::default()
        },
        move |window, cx| {
            window.set_window_title(kind.title());
            cx.new(|cx| OverlayView::new(kind, view_model, cx))
        },
    );
    let model = model.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        let Some(model) = model.upgrade() else { return };
        model.update(cx, |m, _| {
            m.opening.retain(|k| *k != kind);
            match result {
                Ok(handle) => m.overlays.push((kind, handle)),
                Err(e) => {
                    // Without this, each frame would try to open the window again.
                    kind.window_config_mut(&mut m.config).enabled = false;
                    let message = format!(
                        "Cannot open the {} overlay: {e:#}. Turn it on again on the Options page.",
                        kind.title()
                    );
                    report(&m.state, ParseError::new("Overlay", "Window", message));
                }
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_action_covers_each_state() {
        assert_eq!(overlay_action(true, false), OverlayAction::Open);
        assert_eq!(overlay_action(false, true), OverlayAction::Close);
        assert_eq!(overlay_action(true, true), OverlayAction::Keep);
        assert_eq!(overlay_action(false, false), OverlayAction::None);
    }

    #[test]
    fn only_a_locked_overlay_without_data_has_no_window() {
        assert!(!has_window(true, false));
        assert!(has_window(true, true));
        assert!(has_window(false, false));
        assert!(has_window(false, true));
    }

    #[test]
    fn size_source_finds_who_changed_the_size() {
        let last = Some((400.0, 600.0));
        assert_eq!(
            size_source((400.0, 600.0), (400.0, 600.0), last),
            SizeSource::Unchanged
        );
        // The Options page set a new width.
        assert_eq!(
            size_source((500.0, 600.0), (400.0, 600.0), last),
            SizeSource::Config
        );
        // The user dragged the resize corner.
        assert_eq!(
            size_source((400.0, 600.0), (450.0, 640.0), last),
            SizeSource::Window
        );
        // A new window that is not yet at its size.
        assert_eq!(
            size_source((400.0, 600.0), (200.0, 150.0), None),
            SizeSource::Config
        );
    }

    #[test]
    fn size_source_ignores_rounding() {
        assert_eq!(
            size_source((400.0, 600.0), (400.4, 599.6), Some((1.0, 1.0))),
            SizeSource::Unchanged
        );
    }

    #[test]
    fn positions_are_saved_after_the_move_stops() {
        let mut timer = SaveTimer::default();
        assert!(!timer.tick(false) && !timer.is_pending());
        for changed in [true, false, true] {
            assert!(!timer.tick(changed));
            assert!(timer.is_pending());
        }
        let frames_to_save = (1..100).find(|_| timer.tick(false));
        assert_eq!(frames_to_save, Some(SaveTimer::DELAY_FRAMES));
    }

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn a_window_opens_on_the_display_of_its_position() {
        let default = bounds(100.0, 100.0, 200.0, 100.0);
        let displays = [
            (1, bounds(0.0, 0.0, 1920.0, 1080.0)),
            (2, bounds(-1920.0, 0.0, 1920.0, 1080.0)),
        ];
        let on_first = bounds(500.0, 500.0, 200.0, 100.0);
        let on_second = bounds(-900.0, 500.0, 200.0, 100.0);
        let on_no_display = bounds(2500.0, 500.0, 200.0, 100.0);
        for (saved, expected) in [
            (on_first, (Some(1), on_first)),
            (on_second, (Some(2), on_second)),
            (on_no_display, (Some(1), default)),
        ] {
            assert_eq!(place_window(saved, default, &displays), expected);
        }

        // The default position of the right radar is not on a small display.
        let radar = bounds(1750.0, 400.0, 100.0, 100.0);
        assert_eq!(
            place_window(
                on_no_display,
                radar,
                &[(1, bounds(0.0, 0.0, 1280.0, 720.0))]
            ),
            (Some(1), bounds(590.0, 310.0, 100.0, 100.0))
        );
        assert_eq!(
            place_window::<i32>(on_second, default, &[]),
            (None, on_second)
        );
    }
}
