#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};

use checking_fuel::{AppState, ParseError, SenderState, SenderStatus};
use gpui::{AppContext, Bounds, Pixels, Size, WindowBounds, WindowOptions, px, size};
use gpui_component::{ActiveTheme as _, Root, Theme, ThemeMode};

mod app;
mod arb;
mod cards;
mod config;
mod lap_fuel;
mod listener;
mod logging;
mod overlay;
mod pages;
mod pit_now;
mod radar;
mod relative;
mod report;
/// Synthetic race data for the `strategy` unit tests.
#[cfg(test)]
mod scenario;
#[cfg(all(test, feature = "screenshots"))]
mod screenshots;
mod strategy;
#[cfg(test)]
mod testing;
mod ui;
// Only Windows has the joystick and keyboard backend that starts the worker. The other targets
// show and save the settings only.
#[cfg_attr(not(windows), allow(dead_code))]
mod weight_jacker;

use config::OverlayConfig;

/// Opens a file or directory in the system file manager.
fn open_file_location(path: &std::path::Path) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer").arg(path).spawn()?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
    }

    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }

    Ok(())
}

const MAIN_WINDOW_SIZE: Size<Pixels> = size(px(1400.0), px(1000.0));

fn main() {
    logging::init();

    let app_state = Arc::new(Mutex::new(AppState::new()));
    let config_path = OverlayConfig::config_path();
    if let Some(folder) = config_path.parent() {
        // The Options page opens this folder. If this fails, the first save shows the error.
        std::fs::create_dir_all(folder).ok();
    }
    let loaded = OverlayConfig::load(&config_path);
    if let Some(problem) = loaded.problem {
        report::report(&app_state, ParseError::new("Config", "Settings", problem));
    }
    let overlay_config = loaded.config;
    let sender_state = Arc::new(Mutex::new(SenderState::new(
        overlay_config.sender_target.clone(),
    )));
    let weight_jacker_config = Arc::new(Mutex::new(overlay_config.weight_jacker));
    #[cfg(windows)]
    weight_jacker::spawn(weight_jacker_config.clone());

    start_network(
        app_state.clone(),
        sender_state.clone(),
        overlay_config.listen_address.clone(),
    );

    // Without the assets, a checked checkbox has no check mark.
    let application = gpui_platform::application().with_assets(gpui_kit_assets::Assets);
    application.run(move |cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        ui::set_font_families(
            cx.theme().font_family.clone(),
            cx.theme().mono_font_family.clone(),
        );

        let model = cx.new(|_| {
            app::AppModel::new(
                app_state,
                sender_state,
                weight_jacker_config,
                overlay_config,
            )
        });
        app::start_frame_loop(&model, cx);
        app::start_update_check(&model, cx);

        // On a small screen, the title bar of a larger window would be above the screen.
        let screen = cx
            .primary_display()
            .map_or(MAIN_WINDOW_SIZE, |display| display.visible_bounds().size);
        let bounds = Bounds::centered(None, MAIN_WINDOW_SIZE.min(&screen), cx);
        let main_window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1000.0), px(700.0))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Checking");
                // The overlays are windows too, so the app does not quit by itself when the main
                // window closes.
                let closing_model = model.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    closing_model.update(cx, |model, cx| model.save_pending(cx));
                    cx.quit();
                    true
                });
                let view = cx.new(|cx| pages::MainView::new(model, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            // Without the main window, the user cannot see or close the app.
            if let Err(e) = main_window.await {
                log::error!("Cannot open the main window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Starts the listener and the iRacing sender on a background thread.
fn start_network(
    app_state: Arc<Mutex<AppState>>,
    sender_state: Arc<Mutex<SenderState>>,
    listen_address: String,
) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("the tokio runtime starts");
        runtime.block_on(async {
            let sender = tokio::spawn(checking_iracingio::run_sender_loop(sender_state.clone()));
            let listener = tokio::spawn(listener::run(app_state, listen_address));
            // The two tasks do not end, unless one of them panics. The panic is in the log.
            if sender.await.is_err() {
                sender_state.lock().unwrap().status = SenderStatus::Error(
                    "The sender stopped because of an internal error. Start the app again.".into(),
                );
            }
            listener.await.ok();
        });
    });
}
