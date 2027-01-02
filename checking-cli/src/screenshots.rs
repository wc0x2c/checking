//! Draws the images of the README from a simulated race, with no display and no network.
//!
//! The same source must give the same bytes, so that `just check-screenshots` can compare the
//! images. Thus the clock is the test clock of gpui, and the race uses only basic arithmetic. The
//! result of a function such as `sin` can be different on a different CPU.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use checking_fuel::{AppState, LR_CAR_LEFT_RIGHT, LR_CLEAR, SenderState};
use checking_iracingio::ibt::{Corners, Recording, Sample, TireTemperature};
use checking_protocol::{DriverInfo, TelemetryFrame};
use gpui::{
    AppContext as _, Context, Entity, HeadlessAppContext, Pixels, Render, Size, Window, px, size,
};
use gpui_component::{ActiveTheme as _, Root, Theme, ThemeMode};
use image::RgbaImage;
use image::imageops;

use crate::app::AppModel;
use crate::config::OverlayConfig;
use crate::overlay::{OverlayKind, OverlayView};
use crate::pages::MainView;
use crate::ui;

const TRACK_LENGTH_M: f32 = 2414.0;
const LAP_TIME_S: f32 = 24.5;
const RACE_LAPS: i32 = 60;
const TANK_LITERS: f32 = 70.0;
/// The race stops here, at 30% of lap 23.
const COMPLETED_LAPS: i32 = 22;
const LAST_LAP_FRACTION: f32 = 0.3;
const FRAMES_PER_SECOND: i32 = 60;
const FRAMES_PER_LAP: i32 = 1470;

const PLAYER: usize = 4;
const CAR_IN_FRONT: usize = 3;
const CAR_BEHIND: usize = 5;

struct Car {
    name: &'static str,
    number: &'static str,
    license: &'static str,
    irating: i32,
    /// The time to the player on the track. A positive value is in front.
    gap_s: f32,
    laps_down: i32,
    position: i32,
}

#[rustfmt::skip]
const CARS: [Car; 12] = [
    Car { name: "Marco Bellini", number: "4", license: "A 4.71", irating: 5210, gap_s: 7.9, laps_down: 0, position: 1 },
    Car { name: "Tessa Lindqvist", number: "27", license: "A 4.38", irating: 4630, gap_s: 5.2, laps_down: 0, position: 2 },
    Car { name: "Owen Hartley", number: "11", license: "A 3.92", irating: 4015, gap_s: 2.4, laps_down: 0, position: 3 },
    Car { name: "Rafael Quintero", number: "60", license: "B 3.65", irating: 2870, gap_s: 1.1, laps_down: 1, position: 11 },
    Car { name: "You", number: "18", license: "A 4.12", irating: 3540, gap_s: 0.0, laps_down: 0, position: 4 },
    Car { name: "Nina Kowalczyk", number: "8", license: "A 4.05", irating: 3710, gap_s: -0.8, laps_down: 0, position: 5 },
    Car { name: "Jules Fontaine", number: "31", license: "B 3.97", irating: 3120, gap_s: -1.9, laps_down: 0, position: 6 },
    Car { name: "Grant Ellison", number: "77", license: "B 3.20", irating: 2455, gap_s: -3.6, laps_down: 0, position: 7 },
    Car { name: "Hana Mori", number: "5", license: "A 4.44", irating: 3980, gap_s: -6.1, laps_down: 0, position: 8 },
    Car { name: "Pieter Vos", number: "42", license: "C 2.88", irating: 1990, gap_s: -8.3, laps_down: 1, position: 12 },
    Car { name: "Dale Whitlock", number: "9", license: "B 3.51", irating: 2640, gap_s: -10.4, laps_down: 0, position: 9 },
    Car { name: "Ines Carvalho", number: "23", license: "B 3.33", irating: 2510, gap_s: 10.5, laps_down: 0, position: 10 },
];

/// A smooth curve that goes from 0 at `start` to 1 in the middle and back to 0 at `end`.
fn bump(x: f32, start: f32, end: f32) -> f32 {
    let t = (x - start) / (end - start);
    if (0.0..=1.0).contains(&t) {
        let parabola = 4.0 * t * (1.0 - t);
        parabola * parabola
    } else {
        0.0
    }
}

/// The position between the two straights, from 0.0 to 1.0. A lap has two equal halves.
fn half_lap_fraction(lap_fraction: f32) -> f32 {
    (lap_fraction * 2.0).fract()
}

/// A number from -1.0 to 1.0 that looks random and is always the same for a seed.
fn noise(seed: u64) -> f32 {
    // SplitMix64
    let mut bits = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((bits ^ (bits >> 31)) >> 48) as f32 / 32768.0 - 1.0
}

/// The fuel of one lap, with some laps that save fuel and some at full pace.
fn lap_fuel(lap: i32) -> f32 {
    let variation = 0.009 * (lap * 7 % 11) as f32;
    let pace = match lap {
        lap if lap % 6 == 2 => 0.07,
        lap if lap % 7 == 4 => -0.12,
        _ => 0.0,
    };
    1.86 + variation + pace
}

/// The frame after `completed_laps` and a part of the next lap. `gap_of` gives the time from the
/// player to each car.
fn frame(
    completed_laps: i32,
    lap_fraction: f32,
    car_left_right: i32,
    gap_of: fn(usize) -> f32,
) -> TelemetryFrame {
    let lap = completed_laps + 1;
    let drivers: Vec<DriverInfo> = CARS
        .iter()
        .enumerate()
        .map(|(index, car)| {
            let position = lap_fraction + gap_of(index) / LAP_TIME_S;
            let fraction = position.rem_euclid(1.0);
            let car_lap = lap + position.floor() as i32 - car.laps_down;
            DriverInfo {
                est_time: fraction * LAP_TIME_S,
                class_est_lap_time: LAP_TIME_S,
                laps_since_pit: completed_laps,
                ..DriverInfo::new(index as i32, car.name, car.number, car.license, car.irating)
                    .with_track_position(car.position, car_lap, fraction)
            }
        })
        .collect();
    let used_liters: f32 = (1..lap).map(lap_fuel).sum::<f32>() + lap_fraction * lap_fuel(lap);
    let fuel_level = TANK_LITERS - used_liters;
    let corner = half_lap_fraction(lap_fraction);
    TelemetryFrame {
        throttle: 1.0 - 0.65 * bump(corner, 0.2, 0.67),
        brake: 0.45 * bump(corner, 0.25, 0.45),
        session_time: f64::from((completed_laps as f32 + lap_fraction) * LAP_TIME_S),
        lap_current: lap,
        leader_lap: lap,
        lap_last_time: LAP_TIME_S,
        lap_dist_pct: lap_fraction,
        fuel_level,
        fuel_level_pct: fuel_level / TANK_LITERS,
        fuel_max_ltr: TANK_LITERS,
        fuel_capacity: TANK_LITERS,
        pit_sv_fuel: 48.0,
        track_length_meters: TRACK_LENGTH_M,
        session_laps_total: RACE_LAPS,
        session_laps_remain_ex: RACE_LAPS - completed_laps,
        player_car_idx: PLAYER as i32,
        car_left_right,
        driver_count: drivers.len(),
        drivers,
        ..TelemetryFrame::default()
    }
}

/// The state of the app in the race, with the player alone on the track.
fn race() -> AppState {
    let last_lap_frames = (LAST_LAP_FRACTION * FRAMES_PER_LAP as f32) as i32;
    let mut state = AppState::new();
    for tick in 0..=COMPLETED_LAPS * FRAMES_PER_LAP + last_lap_frames {
        let lap_fraction = (tick % FRAMES_PER_LAP) as f32 / FRAMES_PER_LAP as f32;
        let frame = frame(tick / FRAMES_PER_LAP, lap_fraction, LR_CLEAR, |index| {
            CARS[index].gap_s
        });
        state.update(frame, 0);
    }
    state.update_hz(FRAMES_PER_SECOND as u64);
    state
}

/// The same moment of the race, with a car on each side of the player.
fn race_side_by_side() -> AppState {
    let mut state = race();
    let frame = frame(
        COMPLETED_LAPS,
        LAST_LAP_FRACTION,
        LR_CAR_LEFT_RIGHT,
        |index| {
            let seconds_per_meter = LAP_TIME_S / TRACK_LENGTH_M;
            match index {
                CAR_IN_FRONT => 2.1 * seconds_per_meter,
                CAR_BEHIND => -2.9 * seconds_per_meter,
                _ => CARS[index].gap_s,
            }
        },
    );
    state.update(frame, 0);
    state
}

/// A recording of 24 laps, where the right front corner is the lowest.
fn recording() -> Recording {
    const LAPS: i32 = 24;
    /// The height on the straight, and how much the load of a corner decreases it.
    const HEIGHTS_MM: [(f32, f32); 4] = [(13.5, 8.5), (11.0, 10.0), (19.0, 9.0), (15.5, 12.0)];
    /// The mean temperature of a warm tire, and how much a corner increases it.
    const TEMPERATURES_C: [(f32, f32); 4] = [(72.0, 5.0), (91.0, 13.0), (75.0, 6.0), (95.0, 15.0)];

    let corner_load = |lap_fraction: f32| bump(half_lap_fraction(lap_fraction), 0.2, 0.75);
    let mut roughness_mm = [0.0; 4];
    // The first row of the lap after the last one shows that the last lap is complete.
    let samples = (0..=LAPS * FRAMES_PER_LAP)
        .map(|tick| {
            let lap = tick / FRAMES_PER_LAP + 1;
            let lap_fraction = (tick % FRAMES_PER_LAP) as f32 / FRAMES_PER_LAP as f32;
            let load = corner_load(lap_fraction);
            let delayed_load = corner_load((lap_fraction + 0.965).fract());
            let warm = lap as f32 / (lap as f32 + 3.0);

            let mut height = |corner: usize| {
                let (straight_mm, load_mm) = HEIGHTS_MM[corner];
                let seed = tick as u64 * 4 + corner as u64;
                roughness_mm[corner] = 0.8 * roughness_mm[corner] + 0.5 * noise(seed);
                let lap_change_mm = 0.5 * noise(1_000_000 + lap as u64 * 4 + corner as u64);
                straight_mm - load_mm * load + lap_change_mm + roughness_mm[corner]
            };
            let ride_height_mm = Corners {
                left_front: height(0),
                right_front: height(1),
                left_rear: height(2),
                right_rear: height(3),
            };
            let temperature = |corner: usize| {
                let (warm_c, load_c) = TEMPERATURES_C[corner];
                let middle = 45.0 + (warm_c - 45.0) * (0.45 + 0.55 * warm) + load_c * delayed_load;
                TireTemperature {
                    inner: middle + 3.0,
                    middle,
                    outer: middle - 3.0,
                }
            };
            let is_adjusted_in_lap = lap % 4 == 3 && lap_fraction > 0.45;
            Sample {
                session_time_s: f64::from(tick) / f64::from(FRAMES_PER_SECOND),
                lap,
                lap_fraction,
                speed_mps: 98.5 - 7.5 * delayed_load,
                is_on_track: true,
                is_on_pit_road: false,
                ride_height_mm,
                front_bar: Some(2.0),
                rear_bar: Some(4.0),
                weight_jacker: Some(
                    ((lap - 1) / 4 * 2 - 4) as f32 + if is_adjusted_in_lap { 2.0 } else { 0.0 },
                ),
                tire_temperature_c: Some(Corners {
                    left_front: temperature(0),
                    right_front: temperature(1),
                    left_rear: temperature(2),
                    right_rear: temperature(3),
                }),
            }
        })
        .collect();
    Recording {
        track_name: "Simulated Oval".to_owned(),
        is_fixed_setup: false,
        samples,
    }
}

/// Draws the windows of the app without a display.
struct Studio {
    cx: HeadlessAppContext,
}

impl Studio {
    fn new() -> Self {
        let text_system = gpui_platform::current_platform(true).text_system();
        let mut cx = HeadlessAppContext::with_platform(
            text_system,
            Arc::new(gpui_kit_assets::Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_component::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            ui::set_font_families(
                cx.theme().font_family.clone(),
                cx.theme().mono_font_family.clone(),
            );
        });
        Self { cx }
    }

    fn model(&mut self, mut state: AppState) -> Entity<AppModel> {
        // `AppState::update` reads the system clock, but the pedal graph must not depend on it.
        let now = self.cx.background_executor().now();
        for (age, sample) in (0..).zip(state.input_history.iter_mut().rev()) {
            sample.timestamp = now - Duration::from_secs(1) * age / FRAMES_PER_SECOND as u32;
        }
        let config = OverlayConfig::default();
        let sender_state = SenderState::new(config.sender_target.clone());
        self.cx.new(|_| {
            AppModel::new(
                Arc::new(Mutex::new(state)),
                Arc::new(Mutex::new(sender_state)),
                Arc::new(Mutex::new(config.weight_jacker)),
                config,
            )
        })
    }

    fn overlay(&mut self, kind: OverlayKind, model: &Entity<AppModel>) -> RgbaImage {
        let config = OverlayConfig::default();
        let window_config = kind.window_config(&config);
        let window_size = size(px(window_config.width), px(window_config.height));
        let model = model.clone();
        self.draw(window_size, |_, cx| OverlayView::new(kind, model, cx))
    }

    fn page(
        &mut self,
        model: &Entity<AppModel>,
        height: f32,
        prepare: impl FnOnce(&mut MainView, &mut Window, &mut Context<MainView>),
    ) -> RgbaImage {
        let model = model.clone();
        self.draw(size(px(1400.0), px(height)), |window, cx| {
            let view = cx.new(|cx| {
                let mut view = MainView::new(model, window, cx);
                prepare(&mut view, window, cx);
                view
            });
            Root::new(view, window, cx)
        })
    }

    fn draw<V: Render + 'static>(
        &mut self,
        window_size: Size<Pixels>,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> RgbaImage {
        let window = self
            .cx
            .open_window(window_size, |window, cx| cx.new(|cx| build(window, cx)))
            .expect("the window opens")
            .into();
        // An overlay that fits its content asks for its new size in the first draw. The test
        // window applies the size only after a change of the scale.
        for _ in 0..3 {
            self.cx.simulate_window_scale_factor_change(window, 1.0);
            self.cx.run_until_parked();
            self.cx
                .update_window(window, |_, window, cx| window.draw(cx).clear(cx))
                .expect("the window is open");
        }
        self.cx
            .capture_screenshot(window)
            .expect("the computer has a Vulkan renderer")
    }
}

/// Puts images of the same size in rows of two, with a transparent gap.
fn grid(images: &[RgbaImage]) -> RgbaImage {
    const COLUMNS: u32 = 2;
    const GAP: u32 = 8;
    let (width, height) = images[0].dimensions();
    let rows = (images.len() as u32).div_ceil(COLUMNS);
    let mut grid = RgbaImage::new(COLUMNS * (width + GAP) - GAP, rows * (height + GAP) - GAP);
    for (index, image) in (0..).zip(images) {
        let x = index % COLUMNS * (width + GAP);
        let y = index / COLUMNS * (height + GAP);
        imageops::replace(&mut grid, image, x.into(), y.into());
    }
    grid
}

/// Writes the images to the folder in `SCREENSHOTS_DIR`. `just screenshots` runs this.
#[test]
#[ignore = "use `just screenshots`, which has the correct fonts and renderer"]
fn draw_readme_images() {
    let folder =
        PathBuf::from(std::env::var_os("SCREENSHOTS_DIR").expect("SCREENSHOTS_DIR is set"));
    let save = |name: &str, image: RgbaImage| {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().expect("the image has a folder"))
            .expect("the folder is writable");
        image.save(&path).expect("the image is writable");
    };

    let mut studio = Studio::new();
    let model = studio.model(race());
    for (name, kind) in [
        ("overlays/laps-remaining.png", OverlayKind::LapsRemaining),
        ("overlays/fuel-to-add.png", OverlayKind::FuelToAdd),
        ("overlays/relative.png", OverlayKind::Relative),
        ("overlays/pedal-inputs.png", OverlayKind::Pedal),
    ] {
        save(name, studio.overlay(kind, &model));
    }
    let laps_left = [
        OverlayKind::LowLapsLeft,
        OverlayKind::AvgLapsLeft,
        OverlayKind::PushLapsLeft,
        OverlayKind::MaxLapsLeft,
    ]
    .map(|kind| studio.overlay(kind, &model));
    save("overlays/laps-left.png", grid(&laps_left));

    save("pages/fuel.png", studio.page(&model, 850.0, |_, _, _| {}));
    let telemetry = studio.page(&model, 980.0, |view, window, cx| {
        view.show_recording("dallarair18_simulated oval.ibt", recording(), window, cx);
    });
    save("pages/telemetry.png", telemetry);

    let side_by_side = studio.model(race_side_by_side());
    let radars = [OverlayKind::RadarLeft, OverlayKind::RadarRight]
        .map(|kind| studio.overlay(kind, &side_by_side));
    save("overlays/radar.png", grid(&radars));
}
