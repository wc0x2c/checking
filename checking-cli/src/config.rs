use crate::arb::ArbConfig;
use crate::overlay::OverlayKind;
use crate::weight_jacker::WeightJackerConfig;
use anyhow::Context as _;
use checking_fuel::{MAX_CAR_LENGTH_M, MIN_CAR_LENGTH_M};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

const DEFAULT_PORT: u16 = 5555;

/// The largest position or size of an overlay. It is more than the width of four 4K screens.
const MAX_COORDINATE: f32 = 20_000.0;
/// The same limits as the resize corner and the sliders, or wider.
const MIN_WINDOW_SIZE: f32 = 20.0;
const MAX_CARS: usize = 64;
/// The app keeps the pedal inputs for 60 seconds.
const MAX_PEDAL_HISTORY_SECONDS: f32 = 60.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub laps_remaining: OverlayWindowConfig,
    pub fuel_to_add: OverlayWindowConfig,
    pub avg_laps_left: OverlayWindowConfig,
    pub push_laps_left: OverlayWindowConfig,
    pub low_laps_left: OverlayWindowConfig,
    pub max_laps_left: OverlayWindowConfig,
    pub relative: RelativeOverlayConfig,
    pub pedal: PedalOverlayConfig,
    pub radar_left: OverlayWindowConfig,
    pub radar_right: OverlayWindowConfig,
    pub radar: RadarOverlayConfig,
    pub weight_jacker: WeightJackerConfig,
    pub arb: ArbConfig,
    pub locked: bool,
    /// Ask GitHub for a newer release at each start.
    pub check_for_updates: bool,
    pub extra_liters: f32,
    /// The folder with the `.ibt` files. `None` is the default folder of iRacing.
    pub telemetry_folder: Option<PathBuf>,
    /// The `IP address:port` where the GUI waits for a sender.
    pub listen_address: String,
    /// The `host:port` of the GUI that gets the telemetry of this PC. It can be on a second PC.
    pub sender_target: String,
    /// The app does not save this value.
    #[serde(skip)]
    pub fuel_tank_pct: Option<f32>,
}

fn default_extra_liters() -> f32 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RelativeOverlayConfig {
    pub window: OverlayWindowConfig,
    pub show_minimap: bool,
    pub minimap_mode: MinimapMode,
    pub num_positions: usize,
    pub buddy_list: Vec<String>,
    pub warning_list: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PedalOverlayConfig {
    pub window: OverlayWindowConfig,
    pub history_seconds: f32,
}

fn default_pedal_history_seconds() -> f32 {
    20.0
}

/// Settings for the radar indicators that both sides use. The window position
/// and size for each side are in `radar_left` and `radar_right`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RadarOverlayConfig {
    /// Distance in metres in front of and behind the car that the strip shows.
    pub range_m: f32,
    /// Car length to use until the app learns the length for the car class.
    pub fallback_car_length_m: f32,
}

fn default_radar_range_m() -> f32 {
    8.0
}

fn default_radar_fallback_car_length_m() -> f32 {
    4.5
}

impl Default for RadarOverlayConfig {
    fn default() -> Self {
        Self {
            range_m: default_radar_range_m(),
            fallback_car_length_m: default_radar_fallback_car_length_m(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub enum MinimapMode {
    #[default]
    Relative, // The player car stays in the center.
    Absolute, // The start/finish line stays in the center.
}

fn default_num_positions() -> usize {
    7 // 3 ahead, the player and 3 behind
}

impl Default for RelativeOverlayConfig {
    fn default() -> Self {
        Self {
            window: OverlayWindowConfig {
                enabled: false,
                x: 750.0,
                y: 300.0,
                width: 400.0,
                height: 330.0,
            },
            show_minimap: true,
            minimap_mode: MinimapMode::Relative,
            num_positions: default_num_positions(),
            buddy_list: vec![],
            warning_list: vec![],
        }
    }
}

impl Default for PedalOverlayConfig {
    fn default() -> Self {
        Self {
            window: OverlayWindowConfig {
                enabled: false,
                x: 100.0,
                y: 500.0,
                width: 350.0,
                height: 350.0,
            },
            history_seconds: default_pedal_history_seconds(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayWindowConfig {
    pub enabled: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            laps_remaining: OverlayWindowConfig {
                enabled: false,
                x: 100.0,
                y: 100.0,
                width: 288.0,
                height: 134.0,
            },
            fuel_to_add: OverlayWindowConfig {
                enabled: false,
                x: 400.0,
                y: 100.0,
                width: 288.0,
                height: 364.0,
            },
            avg_laps_left: OverlayWindowConfig {
                enabled: false,
                x: 750.0,
                y: 100.0,
                width: 156.0,
                height: 140.0,
            },
            push_laps_left: OverlayWindowConfig {
                enabled: false,
                x: 100.0,
                y: 300.0,
                width: 156.0,
                height: 140.0,
            },
            low_laps_left: OverlayWindowConfig {
                enabled: false,
                x: 400.0,
                y: 300.0,
                width: 156.0,
                height: 140.0,
            },
            max_laps_left: OverlayWindowConfig {
                enabled: false,
                x: 750.0,
                y: 300.0,
                width: 156.0,
                height: 140.0,
            },
            relative: RelativeOverlayConfig::default(),
            pedal: PedalOverlayConfig::default(),
            radar_left: OverlayWindowConfig {
                enabled: false,
                x: 50.0,
                y: 400.0,
                width: 120.0,
                height: 120.0,
            },
            radar_right: OverlayWindowConfig {
                enabled: false,
                x: 1750.0,
                y: 400.0,
                width: 120.0,
                height: 120.0,
            },
            radar: RadarOverlayConfig::default(),
            weight_jacker: WeightJackerConfig::default(),
            arb: ArbConfig::default(),
            locked: true, // The windows cannot move until you unlock them.
            check_for_updates: true,
            extra_liters: default_extra_liters(),
            telemetry_folder: None,
            listen_address: format!("0.0.0.0:{DEFAULT_PORT}"),
            sender_target: format!("127.0.0.1:{DEFAULT_PORT}"),
            fuel_tank_pct: None,
        }
    }
}

impl Default for OverlayWindowConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 150.0,
        }
    }
}

impl OverlayConfig {
    pub fn config_path() -> PathBuf {
        // Windows: C:\Users\<username>\AppData\Roaming\checking\overlay_config.toml
        // If APPDATA is not set, use the current directory.
        let config_dir = if cfg!(target_os = "windows") {
            std::env::var("APPDATA")
                .map(|appdata| PathBuf::from(appdata).join("checking"))
                .unwrap_or_else(|_| PathBuf::from(".").join("checking"))
        } else {
            dirs::config_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("checking")
        };

        config_dir.join("overlay_config.toml")
    }

    /// Reads the config file. A file that does not exist gives the defaults.
    ///
    /// A file that is not valid also gives the defaults, with a problem to show to the user. The
    /// next save replaces that file, so this function first copies it.
    pub fn load(path: &Path) -> LoadedConfig {
        let error = match fs::read_to_string(path) {
            Ok(contents) => match toml::from_str::<Self>(&contents) {
                Ok(mut config) => {
                    config.replace_bad_values();
                    return LoadedConfig {
                        config,
                        problem: None,
                    };
                }
                Err(e) => e.to_string(),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return LoadedConfig {
                    config: Self::default(),
                    problem: None,
                };
            }
            Err(e) => e.to_string(),
        };
        let backup = path.with_extension("invalid.toml");
        let copy_result = match fs::copy(path, &backup) {
            Ok(_) => format!("A copy of the file is in {}.", backup.display()),
            Err(e) => format!(
                "The app could not copy the file ({e}). Copy it before you change a setting, \
                 because the app then replaces it."
            ),
        };
        LoadedConfig {
            config: Self::default(),
            problem: Some(format!(
                "Cannot read the settings in {}, so the app uses the defaults. {copy_result} \
                 The error is: {error}",
                path.display()
            )),
        }
    }

    /// Writes the config file. If the write fails, the old file stays complete.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let contents = toml::to_string_pretty(self)?;
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)
                .with_context(|| format!("Cannot make the folder {}", folder.display()))?;
        }
        // Two copies of the app must not write to the same temporary file.
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let result = fs::File::create(&temporary)
            .and_then(|mut file| {
                file.write_all(contents.as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            fs::remove_file(&temporary).ok();
        }
        result.with_context(|| format!("Cannot write {}", path.display()))
    }

    /// Replaces values that a user can put in the file but that the app cannot use.
    fn replace_bad_values(&mut self) {
        let defaults = Self::default();
        for kind in OverlayKind::ALL {
            let default_window = kind.window_config(&defaults);
            kind.window_config_mut(self)
                .replace_bad_values(default_window);
        }
        self.relative.num_positions = self.relative.num_positions.clamp(1, MAX_CARS);
        self.pedal.history_seconds =
            finite_or(self.pedal.history_seconds, defaults.pedal.history_seconds)
                .clamp(1.0, MAX_PEDAL_HISTORY_SECONDS);
        self.radar.range_m =
            finite_or(self.radar.range_m, defaults.radar.range_m).clamp(1.0, 100.0);
        self.radar.fallback_car_length_m = finite_or(
            self.radar.fallback_car_length_m,
            defaults.radar.fallback_car_length_m,
        )
        .clamp(MIN_CAR_LENGTH_M, MAX_CAR_LENGTH_M);
        self.extra_liters = finite_or(self.extra_liters, defaults.extra_liters).clamp(0.0, 100.0);

        self.listen_address = with_port(&self.listen_address, &defaults.listen_address);
        self.sender_target = with_port(&self.sender_target, &defaults.sender_target);
    }
}

/// The result of [`OverlayConfig::load`].
#[derive(Debug)]
pub struct LoadedConfig {
    pub config: OverlayConfig,
    /// A message for the user, if the file was not readable.
    pub problem: Option<String>,
}

impl OverlayWindowConfig {
    fn replace_bad_values(&mut self, defaults: &Self) {
        let position =
            |value, default| finite_or(value, default).clamp(-MAX_COORDINATE, MAX_COORDINATE);
        let size =
            |value, default| finite_or(value, default).clamp(MIN_WINDOW_SIZE, MAX_COORDINATE);
        self.x = position(self.x, defaults.x);
        self.y = position(self.y, defaults.y);
        self.width = size(self.width, defaults.width);
        self.height = size(self.height, defaults.height);
    }
}

fn finite_or(value: f32, default: f32) -> f32 {
    if value.is_finite() { value } else { default }
}

/// Adds the default port to an address without one. An empty address becomes the default.
fn with_port(address: &str, default: &str) -> String {
    let address = address.trim();
    if address.is_empty() {
        default.to_owned()
    } else if address.contains(':') {
        address.to_owned()
    } else {
        format!("{address}:{DEFAULT_PORT}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A config file from before the radar settings. All overlay sections must
    /// load, with the default radar settings. Thus an upgrade does not reset
    /// the window positions that the user saved.
    const LEGACY_CONFIG: &str = r#"
locked = true

[laps_remaining]
enabled = false
x = 100.0
y = 100.0
width = 250.0
height = 150.0

[radar_left]
enabled = true
x = 50.0
y = 400.0
width = 120.0
height = 120.0

[radar_right]
enabled = true
x = 1750.0
y = 400.0
width = 120.0
height = 120.0
"#;

    #[test]
    fn legacy_config_without_radar_key_still_loads() {
        let cfg: OverlayConfig = toml::from_str(LEGACY_CONFIG).expect("legacy config should parse");

        // The saved values do not change.
        assert!(cfg.locked);
        assert_eq!(cfg.laps_remaining.x, 100.0);
        assert!(cfg.radar_left.enabled);
        assert_eq!(cfg.radar_right.x, 1750.0);

        // The new settings get their default values, and the parse does not fail.
        assert_eq!(cfg.weight_jacker, WeightJackerConfig::default());
        assert_eq!(cfg.arb, ArbConfig::default());
        assert_eq!(cfg.telemetry_folder, None);
        assert_eq!(cfg.radar.range_m, default_radar_range_m());
        assert_eq!(
            cfg.radar.fallback_car_length_m,
            default_radar_fallback_car_length_m()
        );
    }

    #[test]
    fn telemetry_folder_round_trips() {
        for folder in [None, Some(PathBuf::from(r"D:\iRacing\telemetry"))] {
            let cfg = OverlayConfig {
                telemetry_folder: folder.clone(),
                ..OverlayConfig::default()
            };
            let text = toml::to_string_pretty(&cfg).expect("serialize");
            let parsed: OverlayConfig = toml::from_str(&text).expect("deserialize");
            assert_eq!(parsed.telemetry_folder, folder);
        }
    }

    #[test]
    fn radar_config_round_trips() {
        let mut cfg = OverlayConfig::default();
        cfg.radar.range_m = 10.0;
        cfg.radar.fallback_car_length_m = 5.2;

        let text = toml::to_string_pretty(&cfg).expect("serialize");
        let parsed: OverlayConfig = toml::from_str(&text).expect("deserialize");

        assert_eq!(parsed.radar.range_m, 10.0);
        assert_eq!(parsed.radar.fallback_car_length_m, 5.2);
    }

    #[test]
    fn missing_sections_get_the_defaults_of_their_overlay() {
        let cfg: OverlayConfig =
            toml::from_str("[relative]\nnum_positions = 5\n").expect("the config is valid");
        let defaults = OverlayConfig::default();
        assert!(cfg.locked);
        assert!(cfg.check_for_updates);
        assert!(cfg.relative.show_minimap);
        assert_eq!(cfg.relative.window.x, defaults.relative.window.x);
        assert_eq!(cfg.radar_right.x, defaults.radar_right.x);
        assert_eq!(cfg.pedal.window.y, defaults.pedal.window.y);
        assert_eq!(cfg.sender_target, "127.0.0.1:5555");
    }

    #[test]
    fn a_save_can_be_loaded() {
        let folder = TestFolder::new("save");
        let path = folder.0.join("new folder/config.toml");
        let mut cfg = OverlayConfig::default();
        cfg.save(&path).expect("the first save");
        cfg.relative.buddy_list = vec!["Ann".to_owned()];
        cfg.sender_target = "10.0.0.2:6000".to_owned();
        cfg.check_for_updates = false;
        cfg.save(&path).expect("the second save");

        let loaded = OverlayConfig::load(&path);
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.config.relative.buddy_list, ["Ann"]);
        assert_eq!(loaded.config.sender_target, "10.0.0.2:6000");
        assert!(!loaded.config.check_for_updates);
        let files = fs::read_dir(path.parent().expect("a folder")).expect("list");
        assert_eq!(files.count(), 1, "a temporary file is left");
    }

    #[test]
    fn a_missing_file_is_not_a_problem() {
        let folder = TestFolder::new("missing");
        let loaded = OverlayConfig::load(&folder.0.join("config.toml"));
        assert_eq!(loaded.problem, None);
    }

    #[test]
    fn an_invalid_file_is_copied_before_a_save_replaces_it() {
        let folder = TestFolder::new("invalid");
        let path = folder.0.join("config.toml");
        // The second file is UTF-16, which Notepad can write.
        for contents in [&b"extra_liters = oops"[..], b"\xFF\xFEl\0"] {
            fs::write(&path, contents).expect("write");
            let loaded = OverlayConfig::load(&path);
            let problem = loaded.problem.expect("a problem");
            assert!(problem.contains("config.invalid.toml"), "{problem}");
            loaded.config.save(&path).expect("save");
            let copy = fs::read(folder.0.join("config.invalid.toml")).expect("the copy");
            assert_eq!(copy, contents);
        }
    }

    #[test]
    fn bad_values_are_replaced() {
        let folder = TestFolder::new("bad-values");
        let path = folder.0.join("config.toml");
        fs::write(
            &path,
            r#"
extra_liters = nan
sender_target = "10.0.0.2"
listen_address = " "
[radar_left]
x = -inf
y = 1e30
width = 0.0
height = nan
[relative]
num_positions = 0
[pedal]
history_seconds = 0.0
[radar]
range_m = 0.0
fallback_car_length_m = -3.0
"#,
        )
        .expect("write");
        let loaded = OverlayConfig::load(&path);
        assert_eq!(loaded.problem, None);
        let cfg = loaded.config;
        let left = &cfg.radar_left;
        assert_eq!(
            (left.x, left.y, left.width, left.height),
            (50.0, MAX_COORDINATE, MIN_WINDOW_SIZE, 120.0)
        );
        assert_eq!(cfg.extra_liters, 0.5);
        assert_eq!(cfg.sender_target, "10.0.0.2:5555");
        assert_eq!(cfg.listen_address, "0.0.0.0:5555");
        assert_eq!(cfg.relative.num_positions, 1);
        assert_eq!(cfg.pedal.history_seconds, 1.0);
        assert_eq!(cfg.radar.range_m, 1.0);
        assert_eq!(cfg.radar.fallback_car_length_m, MIN_CAR_LENGTH_M);
    }

    /// A new folder that `drop` deletes.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("checking-config-{name}-{}", std::process::id()));
            fs::remove_dir_all(&folder).ok();
            fs::create_dir_all(&folder).expect("make the test folder");
            Self(folder)
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }
}
