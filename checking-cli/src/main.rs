// #![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};

use checking_fuel::{AppState, SenderState};
use checking_protocol::TelemetryFrame;
use gpui::{AppContext, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};
use gpui_component::{ActiveTheme as _, Root, Theme, ThemeMode};

mod app;
mod arb;
mod cards;
mod config;
mod lap_fuel;
mod overlay;
mod pages;
mod pit_now;
mod radar;
mod relative;
/// Synthetic race data for the `strategy` unit tests.
#[cfg(test)]
mod scenario;
mod strategy;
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

fn main() {
    // Set RUST_LOG (for example `gpui=info`) to see the gpui and window messages.
    env_logger::init();

    let app_state = Arc::new(Mutex::new(AppState::new()));
    let sender_state = Arc::new(Mutex::new(SenderState::new("127.0.0.1:5555".to_string())));

    let overlay_config = OverlayConfig::load();
    let weight_jacker_config = Arc::new(Mutex::new(overlay_config.weight_jacker));
    #[cfg(windows)]
    weight_jacker::spawn(weight_jacker_config.clone());

    // Start the network listener and the sender on a background thread.
    let state_clone = app_state.clone();
    let sender_state_clone = sender_state.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let sender_future = checking_iracingio::run_sender_loop(sender_state_clone);
            let receiver_future = run_network_listener(state_clone);

            tokio::select! {
                result = receiver_future => {
                    if let Err(e) = result {
                        eprintln!("Network receiver error: {}", e);
                    }
                }
                _ = sender_future => {
                    eprintln!("Sender loop ended unexpectedly");
                }
            }
        });
    });

    gpui_platform::application().run(move |cx| {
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

        let bounds = Bounds::centered(None, size(px(1400.0), px(1000.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1000.0), px(700.0))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Checking");
                // The overlays are windows too, so the app does not quit by itself when the main
                // window closes.
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                });
                let view = cx.new(|cx| pages::MainView::new(model, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

async fn run_network_listener(state: Arc<Mutex<AppState>>) -> anyhow::Result<()> {
    use checking_fuel::ParseError;
    use deku::DekuContainerRead;
    use futures::StreamExt;
    use std::time::Instant;
    use tokio::net::TcpListener;
    use tokio_util::codec::{FramedRead, LengthDelimitedCodec};

    let listener = TcpListener::bind("0.0.0.0:5555").await?;

    loop {
        match listener.accept().await {
            Ok((socket, addr)) => {
                println!("Client connected: {}", addr);
                let state_clone = state.clone();

                tokio::spawn(async move {
                    let (read, _) = socket.into_split();
                    let mut framed = FramedRead::new(read, LengthDelimitedCodec::new());
                    let mut last_report = Instant::now();
                    let mut frame_count = 0u64;

                    while let Some(frame_result) = framed.next().await {
                        match frame_result {
                            Ok(bytes) => {
                                match TelemetryFrame::from_bytes((&bytes, 0)) {
                                    Ok((_, telem)) => {
                                        let latency = checking_protocol::current_time_ms()
                                            .saturating_sub(telem.timestamp_ms);

                                        frame_count += 1;

                                        let mut app_state = state_clone.lock().unwrap();
                                        app_state.update(telem, latency);

                                        // Update the Hz value each second.
                                        if last_report.elapsed().as_secs() >= 1 {
                                            app_state.update_hz(frame_count);
                                            frame_count = 0;
                                            last_report = Instant::now();
                                        }
                                    }
                                    Err(e) => {
                                        let mut app_state = state_clone.lock().unwrap();
                                        let error = ParseError::new(
                                            "TelemetryFrame",
                                            "Deku",
                                            format!("Failed to parse telemetry frame: {:?}", e),
                                        )
                                        .with_data_preview(&bytes, 32);
                                        app_state.add_parse_error(error);
                                    }
                                }
                            }
                            Err(e) => {
                                let mut app_state = state_clone.lock().unwrap();
                                let error = ParseError::new(
                                    "Network",
                                    "IO",
                                    format!("Failed to read frame from network: {}", e),
                                );
                                app_state.add_parse_error(error);
                            }
                        }
                    }
                });
            }
            Err(e) => {
                eprintln!("Connection error: {}", e);
            }
        }
    }
}
