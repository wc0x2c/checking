//! The app model that all windows share, and the loop that keeps the overlay windows in step with
//! the config.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use checking_fuel::{AppState, SenderState};
use gpui::{
    App, AppContext, AsyncApp, Bounds, Context, Entity, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point, px, size,
};

use crate::config::OverlayConfig;
use crate::overlay::{OverlayKind, OverlaySize, OverlayView};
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
    overlays: Vec<(OverlayKind, WindowHandle<OverlayView>)>,
    /// The size of each open overlay window after the last frame. It tells if the user changed the
    /// size on the Options page or with the resize corner.
    synced_sizes: Vec<(OverlayKind, (f32, f32))>,
    /// The overlays whose window is about to open. A window opens in a later frame.
    opening: Vec<OverlayKind>,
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
            overlays: Vec::new(),
            synced_sizes: Vec::new(),
            opening: Vec::new(),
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
        if let Err(e) = self.config.save() {
            log::error!("Cannot save the config: {e}");
        }
        cx.notify();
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

    /// Locks or unlocks the overlay positions. The positions are saved when the overlays lock.
    pub fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.config.locked = locked;
        if locked {
            self.save(cx);
        } else {
            cx.notify();
        }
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

impl SizeSource {
    /// Each resize on Windows makes a `SetWindowPos` call, and the transparent window blinks.
    /// Thus a window that has the correct size does not resize.
    pub fn needs_resize(self, overlay_size: OverlaySize) -> bool {
        match (self, overlay_size) {
            (SizeSource::Config, _) => true,
            // Only a resizable overlay gives its size to the config.
            (SizeSource::Window, OverlaySize::Fixed(..)) => true,
            (SizeSource::Window, OverlaySize::FromConfig) => false,
            (SizeSource::Unchanged, _) => false,
        }
    }
}

/// Compares the config size and the window size with the size after the last frame.
pub fn size_source(config: (f32, f32), window: (f32, f32), last: Option<(f32, f32)>) -> SizeSource {
    let same = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() <= 0.5 && (a.1 - b.1).abs() <= 0.5;
    match last {
        _ if same(config, window) => SizeSource::Unchanged,
        Some(last) if !same(config, last) => SizeSource::Config,
        Some(_) => SizeSource::Window,
        // The first frame of a new window: the window opened with the config size.
        None => SizeSource::Config,
    }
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
            window_config.enabled && !closed_outside.contains(&kind),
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
                let config_size = kind.window_size(&config);
                let last = synced_sizes
                    .iter()
                    .find(|(k, _)| *k == kind)
                    .map(|(_, s)| *s);
                let bounds = handle.update(cx, |_, window, _| {
                    let bounds = window.bounds();
                    let window_size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let source = size_source(config_size, window_size, last);
                    if source.needs_resize(kind.size()) {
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
        for (kind, bounds) in geometry {
            let window = kind.window_config_mut(&mut m.config);
            // A locked overlay cannot move, so its saved position stays as it is.
            if !locked {
                window.x = f32::from(bounds.origin.x);
                window.y = f32::from(bounds.origin.y);
            }
            if kind.size() == OverlaySize::FromConfig {
                window.width = f32::from(bounds.size.width);
                window.height = f32::from(bounds.size.height);
            }
        }
        if !closed_outside.is_empty() {
            m.save(cx);
        }
    });
}

/// Opens the window of an overlay. The window opens in a later frame, and then goes into the
/// list of open overlays.
fn open_overlay(kind: OverlayKind, config: &OverlayConfig, model: &Entity<AppModel>, cx: &mut App) {
    let window_config = kind.window_config(config);
    let (width, height) = kind.window_size(config);
    let bounds = Bounds {
        origin: point(px(window_config.x), px(window_config.y)),
        size: size(px(width), px(height)),
    };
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
                Err(e) => log::error!("Cannot open the {} overlay: {e}", kind.title()),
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
    fn only_a_wrong_size_needs_a_resize() {
        let fixed = OverlaySize::Fixed(200.0, 100.0);
        assert!(SizeSource::Config.needs_resize(fixed));
        assert!(SizeSource::Config.needs_resize(OverlaySize::FromConfig));
        assert!(SizeSource::Window.needs_resize(fixed));
        assert!(!SizeSource::Window.needs_resize(OverlaySize::FromConfig));
        assert!(!SizeSource::Unchanged.needs_resize(fixed));
        assert!(!SizeSource::Unchanged.needs_resize(OverlaySize::FromConfig));
    }

    #[test]
    fn size_source_ignores_rounding() {
        assert_eq!(
            size_source((400.0, 600.0), (400.4, 599.6), Some((1.0, 1.0))),
            SizeSource::Unchanged
        );
    }
}
