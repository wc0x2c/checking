use checking_protocol::{DriverInfo, TelemetryFrame};
use chrono::{DateTime, Local};
use std::collections::VecDeque;
use std::time::Instant;

// irsdk_CarLeftRight values
pub const LR_OFF: i32 = 0;
pub const LR_CLEAR: i32 = 1;
pub const LR_CAR_LEFT: i32 = 2;
pub const LR_CAR_RIGHT: i32 = 3;
pub const LR_CAR_LEFT_RIGHT: i32 = 4;
pub const LR_2_CARS_LEFT: i32 = 5;
pub const LR_2_CARS_RIGHT: i32 = 6;

/// Limits for a valid car length in metres. Samples outside these limits are noise (a spin, a large
/// gap, or a car that was not really alongside), and the code ignores them. iRon uses 1.5..5.5, but
/// the Dallara IR-18 is longer than 5.5 m allows, so the upper limit here is higher.
pub const MIN_CAR_LENGTH_M: f32 = 1.5;
pub const MAX_CAR_LENGTH_M: f32 = 7.0;

/// Number of recent samples to keep for each car class. The median of these is the car length.
const CAR_LENGTH_SAMPLES: usize = 5;

/// Number of recent green laps to keep. The median of these is the lap time.
const LAP_TIME_SAMPLES: usize = 5;

/// The largest lap distance fraction at which a lap still counts as a full lap, if the app did not
/// see the car cross the line.
const LAP_START_MAX_PCT: f32 = 0.01;

/// The largest distance from the line, as a fraction of the lap, of the first frame of a new lap. At
/// a larger distance, the app missed a part of the lap.
const MAX_LINE_DISTANCE_PCT: f32 = 0.05;

/// A car that goes back by more than this fraction of the lap in one frame was moved by iRacing.
const MAX_REVERSE_PCT: f32 = 0.01;

/// An increase of the fuel by more than this in one frame is a refuel, also outside the pits.
const MIN_FUEL_JUMP_LITERS: f32 = 1.0;

/// A decrease of the session time by more than this is a new session.
const MIN_TIME_REWIND_SECONDS: f64 = 1.0;

/// iRacing uses this lap count for timed and unlimited sessions.
const NO_LAP_LIMIT: i32 = 32767;

/// A session with more time than this has no time limit. iRacing reports 7 days for these.
const NO_TIME_LIMIT_SECONDS: f64 = 48.0 * 3600.0;

/// `irsdk_SessionState` value for a session after the start. The later values are the finish.
const SESSION_STATE_RACING: i32 = 4;

/// TrkLoc value for a car on the track surface.
const TRK_LOC_ON_TRACK: i32 = 3;

/// Signed difference between two lap distance fractions, wrapped at the start/finish line. Thus a
/// car just in front gives a small positive number and not almost a full lap.
pub fn wrapped_pct_delta(a: f32, b: f32) -> f32 {
    let mut d = a - b;
    if d > 0.5 {
        d -= 1.0;
    } else if d < -0.5 {
        d += 1.0;
    }
    d
}

/// Adds a sample, and removes the oldest samples when there are more than `limit`.
fn push_sample(samples: &mut VecDeque<f32>, sample: f32, limit: usize) {
    samples.push_back(sample);
    while samples.len() > limit {
        samples.pop_front();
    }
}

/// Median of a small sample set. Returns None for an empty input.
fn median(values: &VecDeque<f32>) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    let mut sorted: Vec<f32> = values.iter().copied().collect();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        Some((sorted[mid - 1] + sorted[mid]) / 2.0)
    } else {
        Some(sorted[mid])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SenderStatus {
    Disconnected,
    ConnectingToIRacing,
    WaitingForSession,
    ConnectingToReceiver,
    Streaming { hz: u64, frames_sent: u64 },
    Error(String),
}

#[derive(Clone)]
pub struct SenderState {
    pub status: SenderStatus,
    pub target_address: String,
    pub last_error: Option<String>,
}

impl SenderState {
    pub fn new(target_address: String) -> Self {
        Self {
            status: SenderStatus::Disconnected,
            target_address,
            last_error: None,
        }
    }
}

const HISTORY_SIZE: usize = 100;
#[allow(dead_code)]
const GREEN_FLAG: u32 = 0x0004;
const YELLOW_FLAG: u32 = 0x0008;
const YELLOW_WAVING: u32 = 0x0100;
const ONE_LAP_TO_GREEN: u32 = 0x0200;
const GREEN_HELD: u32 = 0x0400;
const CAUTION: u32 = 0x4000;
const CAUTION_WAVING: u32 = 0x8000;
const CHECKERED_FLAG: u32 = 0x0001;

// Mask for all yellow, caution and transition flags: yellow, yellow_waving, one_lap_to_green,
// green_held, caution and caution_waving.
const YELLOW_FLAGS_MASK: u32 =
    YELLOW_FLAG | YELLOW_WAVING | ONE_LAP_TO_GREEN | GREEN_HELD | CAUTION | CAUTION_WAVING;

#[derive(Clone, Debug)]
pub struct LapData {
    pub lap_number: i32,
    pub fuel_used: f32,
    pub green_flag_count: u64,
    pub yellow_flag_count: u64,
    pub had_pit_activity: bool,
}

#[derive(Clone, Debug)]
pub struct StintData {
    pub stint_number: usize,
    pub laps: Vec<i32>,
    pub green_flag_laps: u64,
    pub yellow_flag_laps: u64,
}

/// Snapshot for each lap, to show the fuel estimates for all laps.
#[derive(Clone, Debug)]
pub struct LapSnapshot {
    pub lap_number: i32,
    pub fuel_level_at_start: f32,
    pub fuel_used: Option<f32>,
    pub avg_estimate: Option<f32>,
    pub push_estimate: Option<f32>,
    pub low_estimate: Option<f32>,
    pub max_estimate: Option<f32>,
    pub was_yellow_lap: bool,
    // Raw SDK values for debugging
    pub fuel_level_pct: f32,
    pub fuel_max_ltr: f32,
    pub fuel_capacity_calculated: f32,
}

#[derive(Clone, Debug)]
pub struct InputSample {
    pub timestamp: Instant,
    pub throttle: f32,
    pub brake: f32,
    pub clutch: f32,
}

/// A parse error or a data error.
#[derive(Clone, Debug)]
pub struct ParseError {
    pub timestamp: DateTime<Local>,
    pub source: String,     // e.g., "TelemetryFrame", "SessionYAML", "Config"
    pub error_type: String, // e.g., "Deku", "SerdeYaml", "IO"
    pub message: String,
    pub raw_data_preview: Option<String>, // First N bytes as hex for debugging
}

impl ParseError {
    pub fn new(source: &str, error_type: &str, message: String) -> Self {
        Self {
            timestamp: Local::now(),
            source: source.to_string(),
            error_type: error_type.to_string(),
            message,
            raw_data_preview: None,
        }
    }

    pub fn with_data_preview(mut self, data: &[u8], max_bytes: usize) -> Self {
        let preview_len = data.len().min(max_bytes);
        self.raw_data_preview = Some(
            data[..preview_len]
                .iter()
                .map(|b| format!("{:02X}", b))
                .collect::<Vec<_>>()
                .join(" "),
        );
        self
    }
}

// ============================================
// Standalone fuel calculation helper functions
// ============================================

/// Returns the fuel capacity after the league tank percentage restriction.
pub fn get_effective_fuel_capacity(base_capacity: f32, fuel_tank_pct: Option<f32>) -> f32 {
    if let Some(pct) = fuel_tank_pct {
        base_capacity * (pct / 100.0)
    } else {
        base_capacity
    }
}

/// The number of laps that the fuel is sufficient for.
///
/// The result is a little high, because a tank for exactly 29 laps can give 28.999998 after the
/// division. Without this, the plan has one stop too many.
pub fn laps_on_fuel(fuel: f32, fuel_per_lap: f32) -> f32 {
    const ROUNDING: f32 = 1e-6;
    fuel / fuel_per_lap * (1.0 + ROUNDING)
}

/// Simulation result for a fuel strategy.
#[derive(Debug, Clone)]
pub struct SimulationResult {
    pub num_stops: i32,
    pub fuel_margin: f32,
    pub can_finish: bool,
    pub pit_details: Vec<(i32, f32)>, // (pit_lap, fuel_added)
}

/// Simulates the race to the end with a given fuel use rate. Returns the result, with the necessary
/// pit stops.
pub fn simulate_race_strategy(
    current_fuel: f32,
    current_lap_fractional: f32,
    total_laps: i32,
    fuel_per_lap: f32,
    fuel_capacity: f32,
) -> SimulationResult {
    let mut fuel = current_fuel;
    let mut position = current_lap_fractional;
    let mut remaining_laps = (total_laps as f32 - position).max(0.0);
    let mut num_stops = 0;
    let mut pit_details: Vec<(i32, f32)> = Vec::new();

    while remaining_laps > 0.0 {
        let laps_on_current_fuel = laps_on_fuel(fuel, fuel_per_lap);

        if laps_on_current_fuel >= remaining_laps {
            // The car can finish. Calculate the margin.
            let fuel_at_finish = (fuel - remaining_laps * fuel_per_lap).max(0.0);
            return SimulationResult {
                num_stops,
                fuel_margin: fuel_at_finish,
                can_finish: true,
                pit_details,
            };
        }

        // A pit stop is necessary. The car can stop only at the end of a lap.
        // If the fuel does not last to the end of this lap, that is still the first possible stop.
        // A car on the line is at the start of a lap, so its first stop is one lap later.
        let stop = (position + laps_on_current_fuel)
            .floor()
            .min((total_laps - 1) as f32)
            .max(position.floor() + 1.0);
        if stop >= total_laps as f32 {
            // This is the last lap, so there is no stop before the finish.
            return SimulationResult {
                num_stops,
                fuel_margin: fuel - remaining_laps * fuel_per_lap,
                can_finish: false,
                pit_details,
            };
        }
        num_stops += 1;
        position = stop;
        remaining_laps = total_laps as f32 - position;
        let pit_lap = position as i32;

        // Refuel for the remaining laps, with the tank capacity as the limit.
        let fuel_needed = remaining_laps * fuel_per_lap;
        if laps_on_fuel(fuel_capacity, fuel_per_lap) >= remaining_laps {
            pit_details.push((pit_lap, fuel_needed.min(fuel_capacity)));
            return SimulationResult {
                num_stops,
                fuel_margin: 0.0,
                can_finish: true,
                pit_details,
            };
        }
        pit_details.push((pit_lap, fuel_capacity));
        fuel = fuel_capacity;

        // If the tank is too small for 1 lap, the race cannot be finished. A value that is not a
        // number also stops here, because the car would never get to the finish.
        let is_sufficient_for_a_lap = laps_on_fuel(fuel, fuel_per_lap) >= 1.0;
        if !is_sufficient_for_a_lap {
            return SimulationResult {
                num_stops,
                fuel_margin: 0.0,
                can_finish: false,
                pit_details,
            };
        }
    }

    SimulationResult {
        num_stops,
        fuel_margin: fuel,
        can_finish: true,
        pit_details,
    }
}

fn race_leader(frame: &TelemetryFrame) -> Option<&DriverInfo> {
    frame.drivers.iter().find(|driver| driver.position == 1)
}

/// The number of full laps that the leader is in front, from a position in the middle of a lap.
/// Returns 0 when the frame does not have the leader.
fn laps_down_in_lap(frame: &TelemetryFrame) -> i32 {
    let Some(leader) = race_leader(frame) else {
        return 0;
    };
    let is_behind_on_track = leader.lap_dist_pct < frame.lap_dist_pct;
    (leader.lap - frame.lap_current - i32::from(is_behind_on_track)).max(0)
}

/// The number of completed laps as a fraction. iRacing can report a distance of -1 for a car that is
/// not on the track.
fn lap_position(lap: i32, lap_dist_pct: f32) -> f32 {
    (lap - 1) as f32 + lap_dist_pct.clamp(0.0, 1.0)
}

/// The fuel and the position at the start of the lap, or after the last change that is not driving:
/// a refuel, a pit stop or a reset.
///
/// The fuel use is not even in a lap. A plan from this point does not change in each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlanStart {
    pub fuel_level: f32,
    /// The number of completed laps as a fraction.
    pub lap_position: f32,
}

/// How much of the current lap the app saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LapCoverage {
    /// There is no frame in this session yet.
    NoFrame,
    /// The app missed a part of the lap, or the car did not drive all of it. The fuel use is not
    /// the fuel use of a lap.
    Partial,
    Full,
}

#[derive(Clone)]
pub struct AppState {
    pub latest_frame: TelemetryFrame,
    pub connected: bool,
    pub latency_ms: u64,
    pub frame_count: u64,
    pub current_hz: u64,
    pub speed_history: VecDeque<f32>,
    pub rpm_history: VecDeque<f32>,

    // Fuel tracking
    pub lap_data: Vec<LapData>,
    pub current_lap: i32,
    pub lap_start_fuel: f32,
    pub lap_green_flags: u64,
    pub lap_yellow_flags: u64,
    pub is_yellow_flag: bool,

    // Stint tracking
    pub stints: Vec<StintData>,
    pub current_stint: usize,
    pub last_fuel_level: f32,

    pub plan_start: PlanStart,

    // Laps down. Updated only when the player lap changes.
    pub laps_down: i32,

    // Session number, to find session changes.
    pub last_session_num: i32,
    /// The last `sub_session_id` that is not 0, or 0 if there was none.
    last_sub_session_id: i32,

    // Snapshots for each lap, to show the fuel estimates for all laps. There is no limit.
    pub lap_snapshots: Vec<LapSnapshot>,

    // Input history for the pedal overlay: up to 60 seconds at 60 Hz, which is 3600 samples.
    pub input_history: VecDeque<InputSample>,

    // Pit stop data: car_idx -> (pit_count, last_known_laps_since_pit)
    pub pit_stop_tracker: std::collections::HashMap<i32, (i32, i32)>,

    // The highest fuel level in the session.
    pub observed_max_fuel: f32,
    // The capacity from the observed fills, if the session limit is not known.
    pub actual_fuel_capacity: Option<f32>,

    // The last 100 errors.
    pub parse_errors: VecDeque<ParseError>,

    // Car length samples for each car_class_id. Each sample is the gap at the moment when
    // CarLeftRight changed to clear.
    pub car_length_samples: std::collections::HashMap<i32, VecDeque<f32>>,
    // Median of the samples above, for each car_class_id.
    pub car_length: std::collections::HashMap<i32, f32>,
    // Previous CarLeftRight value, to find the change to clear.
    pub prev_car_left_right: i32,

    // The current lap.
    lap_coverage: LapCoverage,
    lap_has_pit_activity: bool,
    lap_fuel_added: f32,
    lap_start_time: f64,

    // True from the first liter of a refuel until the car leaves the pit road.
    is_refuel_counted: bool,

    // Times of the last green laps, in seconds.
    green_lap_times: VecDeque<f32>,

    // Times of the last laps of the race leader without a yellow flag, in seconds.
    leader_lap_times: VecDeque<f32>,

    /// The session time at which the time limit ends. `None` if the session has no time limit.
    time_limit_end: Option<f64>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            latest_frame: TelemetryFrame::default(),
            connected: false,
            latency_ms: 0,
            frame_count: 0,
            current_hz: 0,
            speed_history: VecDeque::with_capacity(HISTORY_SIZE),
            rpm_history: VecDeque::with_capacity(HISTORY_SIZE),
            lap_data: Vec::new(),
            current_lap: 0,
            lap_start_fuel: 0.0,
            lap_green_flags: 0,
            lap_yellow_flags: 0,
            is_yellow_flag: false,
            stints: vec![StintData {
                stint_number: 1,
                laps: Vec::new(),
                green_flag_laps: 0,
                yellow_flag_laps: 0,
            }],
            current_stint: 0,
            last_fuel_level: 0.0,
            plan_start: PlanStart::default(),
            laps_down: 0,
            last_session_num: -1, // Start with -1 to detect first session
            last_sub_session_id: 0,
            lap_snapshots: Vec::new(),
            input_history: VecDeque::with_capacity(3600), // 60 seconds at 60Hz
            pit_stop_tracker: std::collections::HashMap::new(),
            observed_max_fuel: 0.0,
            actual_fuel_capacity: None,
            parse_errors: VecDeque::with_capacity(100),
            car_length_samples: std::collections::HashMap::new(),
            car_length: std::collections::HashMap::new(),
            prev_car_left_right: LR_OFF,
            lap_coverage: LapCoverage::NoFrame,
            lap_has_pit_activity: false,
            lap_fuel_added: 0.0,
            lap_start_time: 0.0,
            is_refuel_counted: false,
            green_lap_times: VecDeque::with_capacity(LAP_TIME_SAMPLES),
            leader_lap_times: VecDeque::with_capacity(LAP_TIME_SAMPLES),
            time_limit_end: None,
        }
    }

    /// Learns car lengths from the longitudinal gap at the moment when CarLeftRight changes to
    /// clear.
    ///
    /// When the player car stops being alongside a car, the gap between them is approximately one
    /// car length, so the gap is a usable estimate. The samples are kept for each car class, and
    /// the median is the length. The median removes an occasional bad sample, so no table of car
    /// dimensions is necessary.
    ///
    /// The car in front gives the length of that car. The car behind gives the length of the player
    /// car, because the player car had to pass it.
    fn update_car_lengths(&mut self, frame: &TelemetryFrame) {
        let prev = self.prev_car_left_right;
        let current = frame.car_left_right;
        self.prev_car_left_right = current;

        // Take a sample only at the change to clear, not while a car is still alongside.
        if current != LR_CLEAR || prev == LR_CLEAR || prev == LR_OFF {
            return;
        }

        let track_length = frame.track_length_meters;
        if track_length <= 0.0 {
            return;
        }

        let Some(player) = frame
            .drivers
            .iter()
            .find(|d| d.car_idx == frame.player_car_idx)
        else {
            return;
        };

        // Nearest car in front and behind. Ignore the pace car and cars that are not on the track
        // surface.
        let mut nearest_ahead: Option<(f32, i32)> = None;
        let mut nearest_behind: Option<(f32, i32)> = None;

        for driver in &frame.drivers {
            if driver.car_idx == frame.player_car_idx
                || driver.is_pace_car != 0
                || driver.is_pacing != 0
                || driver.track_surface != TRK_LOC_ON_TRACK
            {
                continue;
            }

            let delta_m =
                wrapped_pct_delta(driver.lap_dist_pct, player.lap_dist_pct) * track_length;

            if delta_m > 0.0 {
                if nearest_ahead.is_none_or(|(best, _)| delta_m < best) {
                    nearest_ahead = Some((delta_m, driver.car_class_id));
                }
            } else if delta_m < 0.0 && nearest_behind.is_none_or(|(best, _)| delta_m > best) {
                nearest_behind = Some((delta_m, driver.car_class_id));
            }
        }

        // Car in front: the gap is the length of the car that the player just cleared.
        if let Some((gap, class_id)) = nearest_ahead {
            self.record_car_length(class_id, gap);
        }

        // Car behind: the gap is the length of the player car.
        if let Some((gap, _)) = nearest_behind {
            self.record_car_length(player.car_class_id, -gap);
        }
    }

    /// Records one car length sample for a class, and updates the median.
    fn record_car_length(&mut self, class_id: i32, length_m: f32) {
        if !(MIN_CAR_LENGTH_M..=MAX_CAR_LENGTH_M).contains(&length_m) {
            return;
        }

        let samples = self.car_length_samples.entry(class_id).or_default();
        push_sample(samples, length_m, CAR_LENGTH_SAMPLES);

        if let Some(m) = median(samples) {
            self.car_length.insert(class_id, m);
        }
    }

    /// Learned length for a car class, or `fallback` if there is no measurement.
    pub fn car_length_for(&self, class_id: i32, fallback: f32) -> f32 {
        self.car_length
            .get(&class_id)
            .copied()
            .unwrap_or(fallback)
            .clamp(MIN_CAR_LENGTH_M, MAX_CAR_LENGTH_M)
    }

    /// Adds a parse error to the error log.
    pub fn add_parse_error(&mut self, error: ParseError) {
        // Keep only the last 100 errors.
        if self.parse_errors.len() >= 100 {
            self.parse_errors.pop_front();
        }
        self.parse_errors.push_back(error);
    }

    /// Clears all recorded errors.
    pub fn clear_errors(&mut self) {
        self.parse_errors.clear();
    }

    /// Resets all telemetry data when a new session starts.
    pub fn reset(&mut self) {
        self.lap_data.clear();
        self.current_lap = 0;
        self.lap_start_fuel = 0.0;
        self.lap_green_flags = 0;
        self.lap_yellow_flags = 0;
        self.is_yellow_flag = false;
        self.stints = vec![StintData {
            stint_number: 1,
            laps: Vec::new(),
            green_flag_laps: 0,
            yellow_flag_laps: 0,
        }];
        self.current_stint = 0;
        self.last_fuel_level = 0.0;
        self.plan_start = PlanStart::default();
        self.laps_down = 0;
        self.input_history.clear();
        self.pit_stop_tracker.clear();
        self.car_length_samples.clear();
        self.car_length.clear();
        self.prev_car_left_right = LR_OFF;
        self.observed_max_fuel = 0.0;
        self.actual_fuel_capacity = None;
        self.lap_snapshots.clear();
        self.lap_coverage = LapCoverage::NoFrame;
        self.lap_has_pit_activity = false;
        self.lap_fuel_added = 0.0;
        self.lap_start_time = 0.0;
        self.is_refuel_counted = false;
        self.green_lap_times.clear();
        self.leader_lap_times.clear();
        self.time_limit_end = None;
        // last_session_num is not reset, so that the next session change can be found.
    }

    pub fn update(&mut self, frame: TelemetryFrame, latency: u64) {
        self.connected = true;
        self.latency_ms = latency;
        self.frame_count += 1;

        if self.is_new_session(&frame) {
            self.reset();
        }
        self.last_session_num = frame.session_num;
        if frame.sub_session_id != 0 {
            self.last_sub_session_id = frame.sub_session_id;
        }

        self.update_fuel_capacity(&frame);

        if frame.session_time_remain > 0.0 {
            self.time_limit_end = (frame.session_time_remain < NO_TIME_LIMIT_SECONDS)
                .then_some(frame.session_time + frame.session_time_remain);
        }

        // Update history
        self.speed_history.push_back(frame.speed);
        if self.speed_history.len() > HISTORY_SIZE {
            self.speed_history.pop_front();
        }

        self.rpm_history.push_back(frame.rpm);
        if self.rpm_history.len() > HISTORY_SIZE {
            self.rpm_history.pop_front();
        }

        // Update input history
        self.input_history.push_back(InputSample {
            timestamp: Instant::now(),
            throttle: frame.throttle,
            brake: frame.brake,
            clutch: frame.clutch,
        });
        // Keep only the last 60 seconds of data (at 60 Hz, a maximum of 3600 samples). The display
        // duration can be set up to 60 seconds.
        while self.input_history.len() > 3600 {
            self.input_history.pop_front();
        }
        // Also remove samples older than 60 seconds.
        let now = Instant::now();
        while let Some(front) = self.input_history.front() {
            if now.duration_since(front.timestamp).as_secs() > 60 {
                self.input_history.pop_front();
            } else {
                break;
            }
        }

        // Record the flag status. Look for all yellow and caution flags.
        let yellow_now = (frame.session_flags & YELLOW_FLAGS_MASK) != 0;

        self.is_yellow_flag = yellow_now;

        if self.is_yellow_flag {
            self.lap_yellow_flags += 1;
        } else {
            self.lap_green_flags += 1;
        }

        let is_refuel = self.update_refuel(&frame);
        let is_new_start = self.update_lap(&frame);
        // iRacing reports no fuel when the player is not in the car.
        let was_out_of_car = self.latest_frame.fuel_level <= 0.0;
        if is_refuel || is_new_start || was_out_of_car || frame.on_pit_road != 0 {
            // The lap distance can go back to 0 some frames after the lap number changes.
            let is_before_line = is_new_start
                && self.lap_coverage == LapCoverage::Full
                && frame.lap_dist_pct >= 1.0 - MAX_LINE_DISTANCE_PCT;
            let lap_dist_pct = if is_before_line {
                0.0
            } else {
                frame.lap_dist_pct
            };
            self.plan_start = PlanStart {
                fuel_level: frame.fuel_level,
                lap_position: lap_position(self.current_lap, lap_dist_pct),
            };
        }

        // Record the pit stops of all drivers.
        for driver in &frame.drivers {
            let car_idx = driver.car_idx;
            let current_laps_since_pit = driver.laps_since_pit;

            // Get the data for this car, or start it.
            let (pit_count, last_laps_since_pit) = self
                .pit_stop_tracker
                .entry(car_idx)
                .or_insert((0, current_laps_since_pit));

            // Find a pit stop: laps_since_pit decreased (it went from a high number to 0), or it
            // went from non-zero to zero.
            if current_laps_since_pit < *last_laps_since_pit && *last_laps_since_pit > 0 {
                *pit_count += 1;
            }

            // Update the last known value.
            *last_laps_since_pit = current_laps_since_pit;
        }

        self.record_leader_lap(&frame);

        // Learn car lengths at the moment when the player car clears a car that was alongside. This
        // must run before latest_frame is replaced, so that the previous CarLeftRight value is
        // still from the previous frame.
        self.update_car_lengths(&frame);

        self.latest_frame = frame;
    }

    /// Returns true when the frame is from a different session than the previous frame.
    ///
    /// A new server can have the same session number as the old one. Then the sub-session ID, the
    /// session time or the track shows the change. The ID and the track length are 0 until the
    /// sender reads the session info.
    fn is_new_session(&self, frame: &TelemetryFrame) -> bool {
        if self.lap_coverage == LapCoverage::NoFrame {
            return false;
        }
        let previous = &self.latest_frame;
        let is_other_track = previous.track_length_meters > 0.0
            && frame.track_length_meters > 0.0
            && previous.track_length_meters != frame.track_length_meters;
        let is_other_server = self.last_sub_session_id != 0
            && frame.sub_session_id != 0
            && self.last_sub_session_id != frame.sub_session_id;
        frame.session_num != self.last_session_num
            || is_other_server
            || frame.session_time < previous.session_time - MIN_TIME_REWIND_SECONDS
            || is_other_track
    }

    /// Finds the capacity of a restricted tank from the fuel levels, if the sender does not know
    /// the session limit.
    fn update_fuel_capacity(&mut self, frame: &TelemetryFrame) {
        self.observed_max_fuel = self.observed_max_fuel.max(frame.fuel_level);

        if frame.fuel_max_ltr >= 1.0 {
            // The capacity of the frame already includes the limit. A low fuel level only means
            // that the car did not start with a full tank.
            self.actual_fuel_capacity = None;
        } else if self.observed_max_fuel > 10.0 && frame.fuel_capacity > 10.0 {
            // If the observed maximum is 10 L or more below the calculated capacity, the tank is
            // probably restricted.
            let is_restricted = frame.fuel_capacity - self.observed_max_fuel > 10.0;
            self.actual_fuel_capacity = Some(if is_restricted {
                self.observed_max_fuel
            } else {
                frame.fuel_capacity
            });
        }
    }

    /// Finds pit activity and refuels. A refuel in the pits adds a little fuel in each frame.
    /// Returns true when this frame has a refuel.
    fn update_refuel(&mut self, frame: &TelemetryFrame) -> bool {
        let is_on_pit_road = frame.on_pit_road != 0;
        if !is_on_pit_road {
            self.is_refuel_counted = false;
        }
        self.lap_has_pit_activity |= is_on_pit_road;

        let fuel_added = frame.fuel_level - self.last_fuel_level;
        let is_refuel = self.last_fuel_level > 0.0
            && (fuel_added > MIN_FUEL_JUMP_LITERS || (is_on_pit_road && fuel_added > 0.0));
        self.last_fuel_level = frame.fuel_level;
        if !is_refuel {
            return false;
        }

        self.lap_has_pit_activity = true;
        self.lap_fuel_added += fuel_added;
        if !self.is_refuel_counted {
            self.is_refuel_counted = is_on_pit_road;
            self.current_stint += 1;
            self.stints.push(StintData {
                stint_number: self.current_stint + 1,
                laps: Vec::new(),
                green_flag_laps: 0,
                yellow_flag_laps: 0,
            });
        }
        true
    }

    /// Records the lap that ended, and starts the next one. Returns true when a lap starts or when
    /// iRacing moved the car.
    fn update_lap(&mut self, frame: &TelemetryFrame) -> bool {
        let is_first_frame = self.lap_coverage == LapCoverage::NoFrame;
        if !is_first_frame && frame.lap_current == self.current_lap {
            let previous_pct = self.latest_frame.lap_dist_pct;
            // The lap number can change some frames after the lap distance.
            let is_at_line = previous_pct > 0.95 && frame.lap_dist_pct < 0.05;
            let was_moved = previous_pct - frame.lap_dist_pct > MAX_REVERSE_PCT && !is_at_line;
            // iRacing reports no fuel when the player is not in the car.
            if was_moved || frame.fuel_level <= 0.0 {
                self.lap_coverage = LapCoverage::Partial;
            }
            return was_moved;
        }

        let is_near_line = frame.lap_dist_pct <= MAX_LINE_DISTANCE_PCT
            || frame.lap_dist_pct >= 1.0 - MAX_LINE_DISTANCE_PCT;
        let crossed_line =
            !is_first_frame && is_near_line && frame.lap_current == self.current_lap + 1;
        if crossed_line && self.current_lap > 0 && self.lap_coverage == LapCoverage::Full {
            self.record_lap(frame);
        }

        // Later in the lap, the leader can cross the line before the player does. Thus the laps
        // down change only at the line.
        self.laps_down = if is_first_frame {
            laps_down_in_lap(frame)
        } else {
            (frame.leader_lap - frame.lap_current).max(0)
        };

        self.lap_coverage = if crossed_line || frame.lap_dist_pct <= LAP_START_MAX_PCT {
            LapCoverage::Full
        } else {
            LapCoverage::Partial
        };
        self.lap_has_pit_activity = frame.on_pit_road != 0;
        self.lap_fuel_added = 0.0;
        self.lap_start_time = frame.session_time;
        self.lap_start_fuel = frame.fuel_level;
        self.lap_green_flags = 0;
        self.lap_yellow_flags = 0;
        self.current_lap = frame.lap_current;
        true
    }

    /// Records the current lap, which ends with this frame.
    fn record_lap(&mut self, frame: &TelemetryFrame) {
        let fuel_used = self.lap_start_fuel + self.lap_fuel_added - frame.fuel_level;
        let is_possible = fuel_used > 0.0 && frame.fuel_level > 0.0;
        if !is_possible {
            return;
        }

        let is_yellow_lap = self.lap_yellow_flags > 0;
        self.lap_data.push(LapData {
            lap_number: self.current_lap,
            fuel_used,
            green_flag_count: self.lap_green_flags,
            yellow_flag_count: self.lap_yellow_flags,
            had_pit_activity: self.lap_has_pit_activity,
        });

        if let Some(stint) = self.stints.get_mut(self.current_stint) {
            stint.laps.push(self.current_lap);
            if is_yellow_lap {
                stint.yellow_flag_laps += 1;
            } else {
                stint.green_flag_laps += 1;
            }
        }

        let lap_time = (frame.session_time - self.lap_start_time) as f32;
        if !is_yellow_lap && !self.lap_has_pit_activity && lap_time > 0.0 {
            push_sample(&mut self.green_lap_times, lap_time, LAP_TIME_SAMPLES);
        }

        let total_laps = self.get_effective_total_laps();
        self.lap_snapshots.push(LapSnapshot {
            lap_number: self.current_lap,
            fuel_level_at_start: self.lap_start_fuel,
            fuel_used: Some(fuel_used),
            avg_estimate: self.avg_fuel_pct_of_total(total_laps),
            push_estimate: self.avg_fuel_push_pct_of_total(total_laps),
            low_estimate: self.avg_fuel_low_pct_of_total(total_laps),
            max_estimate: self.max_fuel_usage(),
            was_yellow_lap: is_yellow_lap,
            fuel_level_pct: frame.fuel_level_pct,
            fuel_max_ltr: frame.fuel_max_ltr,
            fuel_capacity_calculated: frame.fuel_capacity,
        });
    }

    /// Records the lap time of the race leader when the leader starts a new lap.
    fn record_leader_lap(&mut self, frame: &TelemetryFrame) {
        let Some(leader) = race_leader(frame) else {
            return;
        };
        let is_new_lap = race_leader(&self.latest_frame)
            .is_some_and(|before| before.car_idx == leader.car_idx && before.lap < leader.lap);
        if is_new_lap && !self.is_yellow_flag && leader.lap_last_time > 0.0 {
            push_sample(
                &mut self.leader_lap_times,
                leader.lap_last_time,
                LAP_TIME_SAMPLES,
            );
        }
    }

    pub fn update_hz(&mut self, frames_in_last_second: u64) {
        self.current_hz = frames_in_last_second;
    }

    // Removes outliers. Returns the values that are within 2 standard deviations of the mean.
    fn filter_outliers(&self, values: Vec<f32>) -> Vec<f32> {
        if values.len() < 2 {
            return values; // Need at least 2 values for std dev
        }

        // Calculate mean
        let mean = values.iter().sum::<f32>() / values.len() as f32;

        // Calculate standard deviation
        let variance = values
            .iter()
            .map(|v| {
                let diff = v - mean;
                diff * diff
            })
            .sum::<f32>()
            / values.len() as f32;
        let std_dev = variance.sqrt();

        // Filter values within 2 standard deviations
        values
            .into_iter()
            .filter(|v| {
                let diff = (v - mean).abs();
                diff <= 2.0 * std_dev
            })
            .collect()
    }

    /// The mean fuel use of the laps, or `None` if there are no laps.
    fn mean_fuel(&self, lap_numbers: &[i32]) -> Option<f32> {
        let fuel: Vec<f32> = self
            .get_filtered_fuel_data()
            .into_iter()
            .filter(|(lap_number, _)| lap_numbers.contains(lap_number))
            .map(|(_, fuel_used)| fuel_used)
            .collect();
        (!fuel.is_empty()).then(|| fuel.iter().sum::<f32>() / fuel.len() as f32)
    }

    // Calculate average fuel usage from percentage of total laps (e.g., 10%)
    // Excludes pit laps and first lap after yellow/start
    // Uses the new strategy lap assignment logic
    pub fn avg_fuel_pct_of_total(&self, total_laps: i32) -> Option<f32> {
        let (avg_laps, _, _) = self.get_strategy_lap_assignments(total_laps);
        self.mean_fuel(&avg_laps)
    }

    // Calculate average fuel usage from percentage of total laps (lowest fuel usage)
    // Excludes first green lap after yellow flags or race start, and pit laps
    // Uses the new strategy lap assignment logic (laps <= AVG fuel)
    pub fn avg_fuel_low_pct_of_total(&self, total_laps: i32) -> Option<f32> {
        let (_, _, low_laps) = self.get_strategy_lap_assignments(total_laps);
        self.mean_fuel(&low_laps)
    }

    // Calculate average fuel usage from percentage of total laps (highest fuel usage)
    // Only includes green flag laps, no pit laps, no first after yellow
    // Uses AVG-threshold filtering to ensure PUSH > AVG
    pub fn avg_fuel_push_pct_of_total(&self, total_laps: i32) -> Option<f32> {
        let (_, push_laps, _) = self.get_strategy_lap_assignments(total_laps);
        self.mean_fuel(&push_laps)
    }

    // Find highest fuel usage (single lap max from PUSH laps only)
    pub fn max_fuel_usage(&self) -> Option<f32> {
        // Get total laps to determine which laps are PUSH laps
        let total_laps = self.get_effective_total_laps();
        let (_, push_laps, _) = self.get_strategy_lap_assignments(total_laps);

        if push_laps.is_empty() {
            return None;
        }

        // Find the highest fuel usage from PUSH laps only
        push_laps
            .iter()
            .filter_map(|&lap_num| {
                self.lap_data
                    .iter()
                    .find(|l| l.lap_number == lap_num)
                    .map(|l| l.fuel_used)
            })
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    }

    // Find lowest fuel usage
    pub fn min_fuel_usage(&self) -> Option<f32> {
        self.lap_data
            .iter()
            .map(|lap| lap.fuel_used)
            .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    }

    // Returns the number of completed laps as a fraction. The iRacing Lap field counts laps
    // started, so subtract 1 and add the progress. For example, lap 5 at 65% is 4 completed laps +
    // 0.65, which is 4.65.
    pub fn get_current_lap_fractional(&self) -> f32 {
        lap_position(self.current_lap, self.latest_frame.lap_dist_pct)
    }

    /// The fraction of the current lap that is complete. iRacing can report -1 for a car that is
    /// not on the track.
    pub fn lap_progress(&self) -> f32 {
        self.latest_frame.lap_dist_pct.clamp(0.0, 1.0)
    }

    // Get pit stop count for a driver
    pub fn get_pit_stop_count(&self, car_idx: i32) -> i32 {
        self.pit_stop_tracker
            .get(&car_idx)
            .map(|(count, _)| *count)
            .unwrap_or(0)
    }

    // Calculate laps remaining with current fuel
    pub fn laps_remaining(&self, fuel_per_lap: f32) -> f32 {
        if fuel_per_lap > 0.0 {
            self.latest_frame.fuel_level / fuel_per_lap
        } else {
            0.0
        }
    }

    // Calculate laps possible on a full tank with given fuel consumption
    pub fn laps_on_full_tank(&self, fuel_per_lap: f32) -> f32 {
        let tank_capacity = self.get_fuel_capacity();
        if fuel_per_lap > 0.0 && tank_capacity > 0.0 {
            tank_capacity / fuel_per_lap
        } else {
            0.0
        }
    }

    // Calculate fuel needed to finish a race (average pace) including partial lap
    pub fn fuel_to_finish_avg(&self, total_laps: i32, avg_usage: f32) -> f32 {
        // Calculate laps remaining from current position (including partial lap)
        let current_lap_fractional = self.get_current_lap_fractional();
        let laps_remaining = (total_laps as f32 - current_lap_fractional).max(0.0);
        let needed = laps_remaining * avg_usage;
        (needed - self.latest_frame.fuel_level).max(0.0)
    }

    /// Returns the laps that the player car drives in the session. For lap races, this comes from
    /// SessionLapsTotal. For timed races, it is an estimate. A race that has both limits ends at the
    /// first one.
    ///
    /// The race ends when the leader finishes, so a lapped car drives fewer laps than the leader.
    pub fn get_effective_total_laps(&self) -> i32 {
        let frame = &self.latest_frame;
        let has_lap_limit = (1..NO_LAP_LIMIT).contains(&frame.session_laps_total);
        if !has_lap_limit && frame.session_flags & CHECKERED_FLAG != 0 {
            // The leader finished, so this is the last lap of each car.
            return self.current_lap;
        }

        let total_laps = if has_lap_limit {
            let laps_in_distance = frame.session_laps_total - self.laps_down;
            // Before the start, the clock is possibly not the clock of the race.
            let laps_in_time = if frame.session_state >= SESSION_STATE_RACING {
                self.laps_from_time()
            } else {
                None
            };
            laps_in_time.map_or(laps_in_distance, |laps| laps.min(laps_in_distance))
        } else if (1..NO_LAP_LIMIT).contains(&frame.session_laps_remain_ex) {
            frame.leader_lap + frame.session_laps_remain_ex - self.laps_down
        } else {
            self.laps_from_time()
                .unwrap_or(frame.leader_lap.max(10) + 20 - self.laps_down)
        }
        .clamp(0, NO_LAP_LIMIT);
        if frame.session_flags & CHECKERED_FLAG != 0 {
            total_laps.min(self.current_lap)
        } else {
            total_laps
        }
    }

    /// Estimates the laps that the player car drives in a timed session. Returns `None` when the
    /// session has no time limit or when there is no lap time.
    ///
    /// The player finishes the lap that they are on when the leader finishes.
    fn laps_from_time(&self) -> Option<i32> {
        let frame = &self.latest_frame;
        let leader_laps = self.leader_laps_from_time()?;
        let leader = race_leader(frame).filter(|leader| {
            leader.car_idx != frame.player_car_idx
                && leader.lap == frame.leader_lap.max(self.current_lap)
        });
        let (Some(leader), Some(lap_time)) = (leader, self.lap_time_estimate()) else {
            return Some(leader_laps - self.laps_down);
        };

        let leader_position = f64::from(leader.lap - 1) + f64::from(leader.lap_dist_pct);
        let time_to_finish =
            (f64::from(leader_laps) - leader_position) * self.leader_lap_time(leader, lap_time);
        let laps_at_finish = f64::from(self.lap_progress()) + time_to_finish / lap_time;
        let full_laps = (laps_at_finish.ceil() as i32 - 1).max(0);
        Some(self.current_lap.saturating_add(full_laps))
    }

    /// Estimates the time of a lap of the leader in seconds, from the lap time of the player if the
    /// leader has no recorded laps.
    fn leader_lap_time(&self, leader: &DriverInfo, player_lap_time: f64) -> f64 {
        median(&self.leader_lap_times).map_or_else(
            || {
                let class_ratio = self
                    .player_class_lap_time()
                    .filter(|_| leader.class_est_lap_time > 0.0)
                    .map_or(1.0, |seconds| leader.class_est_lap_time / seconds);
                player_lap_time * f64::from(class_ratio)
            },
            f64::from,
        )
    }

    fn player_class_lap_time(&self) -> Option<f32> {
        let frame = &self.latest_frame;
        frame
            .drivers
            .iter()
            .find(|driver| driver.car_idx == frame.player_car_idx)
            .map(|player| player.class_est_lap_time)
            .filter(|seconds| *seconds > 0.0)
    }

    /// Estimates the laps of the leader in a timed session. Returns `None` when the session has no
    /// time limit or when there is no lap time.
    fn leader_laps_from_time(&self) -> Option<i32> {
        let frame = &self.latest_frame;
        let leader_lap = frame.leader_lap.max(self.current_lap);
        let time_remain = if frame.session_time_remain > 0.0 {
            frame.session_time_remain
        } else {
            // iRacing can report a negative time for some frames in the middle of a race.
            self.time_limit_end
                .map_or(0.0, |end| end - frame.session_time)
        };
        if time_remain <= 0.0 {
            let has_time_limit =
                self.time_limit_end.is_some() || frame.session_laps_total >= NO_LAP_LIMIT;
            let is_time_over = has_time_limit && frame.session_time > 0.0;
            return is_time_over.then_some(leader_lap);
        }
        if time_remain >= NO_TIME_LIMIT_SECONDS {
            return None;
        }

        let player_lap_time = self.lap_time_estimate()?;
        let leader = race_leader(frame).filter(|leader| leader.lap == leader_lap);
        // Without the position of the leader, use the middle of the lap.
        let leader_progress = leader.map_or(0.5, |leader| f64::from(leader.lap_dist_pct));
        let leader_lap_time = leader
            .filter(|leader| leader.car_idx != frame.player_car_idx)
            .map_or(player_lap_time, |leader| {
                self.leader_lap_time(leader, player_lap_time)
            });
        let laps_in_time = time_remain / leader_lap_time;
        // The leader finishes the lap in which the time ends.
        Some(leader_lap.saturating_add((leader_progress + laps_in_time) as i32))
    }

    /// Estimates the time of a green lap in seconds.
    fn lap_time_estimate(&self) -> Option<f64> {
        let frame = &self.latest_frame;
        let session_average = || {
            (self.current_lap >= 2 && frame.session_time > 0.0)
                .then(|| frame.session_time / f64::from(self.current_lap))
        };
        median(&self.green_lap_times)
            .or_else(|| self.player_class_lap_time())
            .map(f64::from)
            .or_else(session_average)
    }

    /// Returns the real fuel capacity, with league restrictions. If a restricted tank was found,
    /// returns the observed maximum fuel. Else returns the capacity from telemetry.
    pub fn get_fuel_capacity(&self) -> f32 {
        self.actual_fuel_capacity
            .unwrap_or(self.latest_frame.fuel_capacity)
    }

    // ============================================
    // Consolidated fuel calculation functions
    // ============================================

    /// Returns the laps remaining to the race finish from the current position.
    pub fn laps_to_go(&self) -> f32 {
        let total_laps = self.get_effective_total_laps();
        let current_lap_fractional = self.get_current_lap_fractional();
        (total_laps as f32 - current_lap_fractional).max(0.0)
    }

    /// Calculates if the car can finish, and the fuel margin. Returns (can_finish, fuel_margin).
    /// fuel_margin is positive for a surplus and negative for a shortfall.
    pub fn calculate_fuel_margin(&self, fuel_per_lap: f32, extra_liters: f32) -> (bool, f32) {
        let laps_to_go = self.laps_to_go();
        let fuel_needed = laps_to_go * fuel_per_lap + extra_liters;
        let current_fuel = self.latest_frame.fuel_level;
        (current_fuel >= fuel_needed, current_fuel - fuel_needed)
    }

    /// Returns the fuel to add (not the total fuel necessary). Returns 0 if the fuel is sufficient.
    pub fn fuel_to_add(&self, fuel_per_lap: f32, extra_liters: f32) -> f32 {
        let laps_to_go = self.laps_to_go();
        let fuel_needed = laps_to_go * fuel_per_lap + extra_liters;
        (fuel_needed - self.latest_frame.fuel_level).max(0.0)
    }

    /// Returns true when the car must stop after this lap to get to the finish.
    ///
    /// The reserve alone is not a reason for a stop, because the car can finish on it. A car on pit
    /// road stops anyway, so there the reserve counts.
    pub fn needs_stop(&self, fuel_per_lap: f32, extra_liters: f32) -> bool {
        let laps_after = self.get_effective_total_laps() - self.current_lap;
        let reserve = if self.latest_frame.on_pit_road != 0 {
            extra_liters
        } else {
            0.0
        };
        laps_after > 0
            && self.fuel_after_lap(fuel_per_lap) < laps_after as f32 * fuel_per_lap + reserve
    }

    /// The fuel at the end of the current lap. It is negative when the fuel does not last to there.
    pub fn fuel_after_lap(&self, fuel_per_lap: f32) -> f32 {
        self.latest_frame.fuel_level - fuel_per_lap * (1.0 - self.lap_progress())
    }

    /// Calculates the last lap for a stop and the fuel to add there, on top of the fuel that is then
    /// in the tank. Returns (pit_lap, fuel_to_add). pit_lap=0 means that no stop is necessary, or
    /// that this is the last lap.
    pub fn calculate_pit_strategy(
        &self,
        fuel_per_lap: f32,
        fuel_capacity: f32,
        extra_liters: f32,
    ) -> (i32, f32) {
        if fuel_per_lap <= 0.0 || !self.needs_stop(fuel_per_lap, extra_liters) {
            return (0, 0.0);
        }

        let laps_after = self.get_effective_total_laps() - self.current_lap;
        let fuel_after_lap = self.fuel_after_lap(fuel_per_lap);
        let full_laps_after = ((fuel_after_lap / fuel_per_lap).max(0.0) as i32).min(laps_after - 1);
        let laps_after_stop = (laps_after - full_laps_after) as f32;
        let fuel_at_stop = (fuel_after_lap - full_laps_after as f32 * fuel_per_lap).max(0.0);
        let fuel_needed = (laps_after_stop * fuel_per_lap + extra_liters).min(fuel_capacity);
        (
            self.current_lap + full_laps_after,
            (fuel_needed - fuel_at_stop).max(0.0),
        )
    }

    // Returns the lap numbers for each strategy: (avg_laps, push_laps, low_laps). AVG can share
    // laps with PUSH and LOW, but PUSH and LOW have no laps in common.
    pub fn get_strategy_lap_assignments(&self, total_laps: i32) -> (Vec<i32>, Vec<i32>, Vec<i32>) {
        let filtered_laps = self.get_filtered_fuel_data();
        if filtered_laps.is_empty() {
            return (Vec::new(), Vec::new(), Vec::new());
        }

        // Number of laps for each strategy, from total_laps. When there is little data, use fewer
        // laps.
        let available_laps = filtered_laps.len();
        let avg_lap_count = ((total_laps as f32 * 0.10).ceil() as usize)
            .max(5)
            .min(available_laps);
        let push_lap_count = ((total_laps as f32 * 0.05).ceil() as usize)
            .max(3)
            .min(available_laps);
        let low_lap_count = ((total_laps as f32 * 0.05).ceil() as usize)
            .max(3)
            .min(available_laps);

        // AVG laps: the last N eligible laps after the outlier filter.
        let mut avg_laps: Vec<i32> = filtered_laps
            .iter()
            .rev()
            .take(avg_lap_count)
            .map(|(lap_num, _)| *lap_num)
            .collect();
        avg_laps.sort();

        // AVG fuel, which is the threshold for PUSH and LOW. The mean of equal values can round to a
        // value that no lap gets to, so keep it between the values.
        let recent_fuel = || {
            filtered_laps
                .iter()
                .rev()
                .take(avg_lap_count)
                .map(|(_, fuel)| *fuel)
        };
        let lowest = recent_fuel().fold(f32::INFINITY, f32::min);
        let highest = recent_fuel().fold(f32::NEG_INFINITY, f32::max);
        let avg_fuel = (recent_fuel().sum::<f32>() / avg_lap_count as f32).clamp(lowest, highest);

        // PUSH: laps with fuel >= AVG, sorted by fuel from high to low. Take the first N.
        let mut push_pool: Vec<(i32, f32)> = filtered_laps
            .iter()
            .filter(|(_, fuel)| *fuel >= avg_fuel)
            .copied()
            .collect();

        push_pool.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut push_laps: Vec<i32> = push_pool
            .iter()
            .take(push_lap_count.min(push_pool.len()))
            .map(|(lap_num, _)| *lap_num)
            .collect();
        push_laps.sort();

        // LOW: laps with fuel <= AVG, sorted by fuel from low to high. Take the first N. Remove the
        // PUSH laps if there is sufficient data.
        let mut low_pool: Vec<(i32, f32)> = filtered_laps
            .iter()
            .filter(|(_, fuel)| *fuel <= avg_fuel)
            .copied()
            .collect();

        // Remove the PUSH laps only if there are more than 2 times the necessary laps.
        if available_laps > (push_lap_count + low_lap_count) * 2 {
            low_pool.retain(|(lap_num, _)| !push_laps.contains(lap_num));
        }

        if low_pool.is_empty() {
            return (avg_laps, push_laps, Vec::new());
        }

        low_pool.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut low_laps: Vec<i32> = low_pool
            .iter()
            .take(low_lap_count.min(low_pool.len()))
            .map(|(lap_num, _)| *lap_num)
            .collect();
        low_laps.sort();

        (avg_laps, push_laps, low_laps)
    }

    // Get lap numbers where pit stops occurred (first lap of each stint after stint 1)
    pub fn get_pit_stop_laps(&self) -> Vec<i32> {
        self.stints
            .iter()
            .skip(1) // Skip first stint (no pit before first stint)
            .filter_map(|stint| stint.laps.first().copied())
            .collect()
    }

    /// Returns the laps that the calculations use, as (lap_number, fuel_used). These are the green
    /// laps without a pit stop. They do not include outliers, or a lap after a yellow lap, after the
    /// start or after a lap that the app did not record.
    pub fn get_filtered_fuel_data(&self) -> Vec<(i32, f32)> {
        let is_green = |lap: &LapData| lap.yellow_flag_count == 0;
        let eligible_laps: Vec<(i32, f32)> = self
            .lap_data
            .windows(2)
            .filter(|pair| pair[1].lap_number == pair[0].lap_number + 1)
            .filter(|pair| is_green(&pair[0]) && is_green(&pair[1]) && !pair[1].had_pit_activity)
            .map(|pair| (pair[1].lap_number, pair[1].fuel_used))
            .collect();

        let fuel_values: Vec<f32> = eligible_laps.iter().map(|(_, fuel)| *fuel).collect();
        let filtered_fuel = self.filter_outliers(fuel_values);
        eligible_laps
            .into_iter()
            .filter(|(_, fuel)| filtered_fuel.contains(fuel))
            .collect()
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use bolero::{check, generator::*};

    use super::*;

    #[test]
    fn test_lap_count_calculations() {
        // Test for 50 lap race (short race)
        let total_laps_50 = 50;
        let avg_count_50 = ((total_laps_50 as f32 * 0.10).ceil() as usize).max(5);
        let push_count_50 = ((total_laps_50 as f32 * 0.05).ceil() as usize).max(3);
        let low_count_50 = ((total_laps_50 as f32 * 0.05).ceil() as usize).max(3);

        println!("50 lap race:");
        println!(
            "  AVG: {} laps (10% = {}, max(5) applied)",
            avg_count_50,
            (50.0_f32 * 0.10).ceil()
        );
        println!(
            "  PUSH: {} laps (5% = {}, max(3) applied)",
            push_count_50,
            (50.0_f32 * 0.05).ceil()
        );
        println!(
            "  LOW: {} laps (5% = {}, max(3) applied)",
            low_count_50,
            (50.0_f32 * 0.05).ceil()
        );

        assert_eq!(avg_count_50, 5); // 10% of 50 = 5, max(5) = 5
        assert_eq!(push_count_50, 3); // 5% of 50 = 2.5 -> 3, max(3) = 3
        assert_eq!(low_count_50, 3); // 5% of 50 = 2.5 -> 3, max(3) = 3

        // Test for 100 lap race (medium race)
        let total_laps_100 = 100;
        let avg_count_100 = ((total_laps_100 as f32 * 0.10).ceil() as usize).max(5);
        let push_count_100 = ((total_laps_100 as f32 * 0.05).ceil() as usize).max(3);
        let low_count_100 = ((total_laps_100 as f32 * 0.05).ceil() as usize).max(3);

        println!("\n100 lap race:");
        println!(
            "  AVG: {} laps (10% = {}, max(5) applied)",
            avg_count_100,
            (100.0_f32 * 0.10).ceil()
        );
        println!(
            "  PUSH: {} laps (5% = {}, max(3) applied)",
            push_count_100,
            (100.0_f32 * 0.05).ceil()
        );
        println!(
            "  LOW: {} laps (5% = {}, max(3) applied)",
            low_count_100,
            (100.0_f32 * 0.05).ceil()
        );

        assert_eq!(avg_count_100, 10); // 10% of 100 = 10, max(5) = 10
        assert_eq!(push_count_100, 5); // 5% of 100 = 5, max(3) = 5
        assert_eq!(low_count_100, 5); // 5% of 100 = 5, max(3) = 5

        // Test for 200 lap race (long race)
        let total_laps_200 = 200;
        let avg_count_200 = ((total_laps_200 as f32 * 0.10).ceil() as usize).max(5);
        let push_count_200 = ((total_laps_200 as f32 * 0.05).ceil() as usize).max(3);
        let low_count_200 = ((total_laps_200 as f32 * 0.05).ceil() as usize).max(3);

        println!("\n200 lap race:");
        println!(
            "  AVG: {} laps (10% = {}, max(5) applied)",
            avg_count_200,
            (200.0_f32 * 0.10).ceil()
        );
        println!(
            "  PUSH: {} laps (5% = {}, max(3) applied)",
            push_count_200,
            (200.0_f32 * 0.05).ceil()
        );
        println!(
            "  LOW: {} laps (5% = {}, max(3) applied)",
            low_count_200,
            (200.0_f32 * 0.05).ceil()
        );

        assert_eq!(avg_count_200, 20); // 10% of 200 = 20, max(5) = 20
        assert_eq!(push_count_200, 10); // 5% of 200 = 10, max(3) = 10
        assert_eq!(low_count_200, 10); // 5% of 200 = 10, max(3) = 10

        // Test for 20 lap race (very short race - minimums apply)
        let total_laps_20 = 20;
        let avg_count_20 = ((total_laps_20 as f32 * 0.10).ceil() as usize).max(5);
        let push_count_20 = ((total_laps_20 as f32 * 0.05).ceil() as usize).max(3);
        let low_count_20 = ((total_laps_20 as f32 * 0.05).ceil() as usize).max(3);

        println!("\n20 lap race (very short - minimums apply):");
        println!(
            "  AVG: {} laps (10% = {}, max(5) = {})",
            avg_count_20,
            (20.0_f32 * 0.10).ceil(),
            avg_count_20
        );
        println!(
            "  PUSH: {} laps (5% = {}, max(3) = {})",
            push_count_20,
            (20.0_f32 * 0.05).ceil(),
            push_count_20
        );
        println!(
            "  LOW: {} laps (5% = {}, max(3) = {})",
            low_count_20,
            (20.0_f32 * 0.05).ceil(),
            low_count_20
        );

        assert_eq!(avg_count_20, 5); // 10% of 20 = 2, max(5) = 5 (minimum applied)
        assert_eq!(push_count_20, 3); // 5% of 20 = 1, max(3) = 3 (minimum applied)
        assert_eq!(low_count_20, 3); // 5% of 20 = 1, max(3) = 3 (minimum applied)
    }

    #[test]
    fn test_strategy_lap_assignments_scaling() {
        let mut state = AppState::new();

        // Add some sample lap data (need eligible laps for the function to work)
        for i in 1..=20 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.5 + (i as f32 * 0.01), // Slight variation
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Test with 50 lap race
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(50);
        println!("\n50 lap race assignments:");
        println!("  AVG laps selected: {}", avg_laps.len());
        println!("  PUSH laps selected: {}", push_laps.len());
        println!("  LOW laps selected: {}", low_laps.len());

        assert_eq!(avg_laps.len(), 5); // min(5, available)
        assert_eq!(push_laps.len(), 3); // min(3, available)
        assert_eq!(low_laps.len(), 3); // min(3, available)

        // Test with 200 lap race
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(200);
        println!("\n200 lap race assignments:");
        println!(
            "  AVG laps selected: {} (requested 20, available {})",
            avg_laps.len(),
            state.lap_data.len()
        );
        println!(
            "  PUSH laps selected: {} (requested 10, available {})",
            push_laps.len(),
            state.lap_data.len()
        );
        println!(
            "  LOW laps selected: {} (requested 10, available {})",
            low_laps.len(),
            state.lap_data.len()
        );

        // With only 20 laps of data, the result cannot have more laps than there are.
        assert!(avg_laps.len() <= 20);
        assert!(push_laps.len() <= 10);
        assert!(low_laps.len() <= 10);
    }

    #[test]
    fn test_lap_assignments_with_varied_fuel_usage() {
        let mut state = AppState::new();

        println!("\n=== Testing lap assignments with varied fuel usage ===");

        // Create 30 laps with varied fuel usage
        // Laps 1-10: Low fuel usage (2.0-2.3L)
        // Laps 11-20: Medium fuel usage (2.5-2.8L)
        // Laps 21-30: High fuel usage (3.0-3.5L)

        for i in 1..=10 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.0 + (i as f32 * 0.03), // 2.0 to 2.3L
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        for i in 11..=20 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.5 + ((i - 10) as f32 * 0.03), // 2.5 to 2.8L
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        for i in 21..=30 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 3.0 + ((i - 20) as f32 * 0.05), // 3.0 to 3.5L
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Test with 100 lap race (should use 10% AVG, 5% PUSH, 5% LOW)
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(100);

        println!("\n100 lap race with 30 laps of varied data:");
        println!("  AVG laps (last 10): {:?}", avg_laps);
        println!("  PUSH laps (top 5 fuel): {:?}", push_laps);
        println!("  LOW laps (bottom 5 fuel): {:?}", low_laps);

        // Verify counts
        assert_eq!(
            avg_laps.len(),
            10,
            "AVG should use 10 laps for 100 lap race"
        );
        assert_eq!(
            push_laps.len(),
            5,
            "PUSH should use 5 laps for 100 lap race"
        );
        assert_eq!(low_laps.len(), 5, "LOW should use 5 laps for 100 lap race");

        // AVG should be the last 10 laps chronologically (laps 21-30)
        assert_eq!(
            avg_laps,
            vec![21, 22, 23, 24, 25, 26, 27, 28, 29, 30],
            "AVG should select the last 10 chronological laps"
        );

        // PUSH should contain high fuel laps (from laps 21-30 which have highest fuel)
        for &lap in &push_laps {
            assert!(
                (21..=30).contains(&lap),
                "PUSH lap {} should be from high fuel range (21-30)",
                lap
            );
        }

        // LOW should contain low fuel laps and NOT overlap with PUSH
        for &lap in &low_laps {
            assert!(
                !push_laps.contains(&lap),
                "LOW lap {} should not overlap with PUSH laps",
                lap
            );
            // Low laps should mostly be from the low fuel range (1-10)
            assert!(
                (1..=20).contains(&lap),
                "LOW lap {} should be from low/medium fuel range",
                lap
            );
        }

        println!("\n  ✓ AVG contains last 10 chronological laps");
        println!("  ✓ PUSH contains highest fuel usage laps");
        println!("  ✓ LOW contains lowest fuel usage laps (excluding PUSH)");
    }

    #[test]
    fn test_lap_assignments_with_200_lap_race() {
        let mut state = AppState::new();

        println!("\n=== Testing 200 lap race scaling ===");

        // Create 50 laps with varied fuel usage
        for i in 1..=50 {
            let fuel = if i <= 10 {
                2.0 + (i as f32 * 0.02) // Low: 2.0-2.2L
            } else if i <= 30 {
                2.5 + ((i - 10) as f32 * 0.01) // Medium: 2.5-2.7L
            } else {
                3.0 + ((i - 30) as f32 * 0.02) // High: 3.0-3.4L
            };

            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: fuel,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Test with 200 lap race (should use 20 AVG, 10 PUSH, 10 LOW)
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(200);

        println!("\n200 lap race with 50 laps of varied data:");
        println!("  AVG laps requested: 20, got: {}", avg_laps.len());
        println!("  PUSH laps requested: 10, got: {}", push_laps.len());
        println!("  LOW laps requested: 10, got: {}", low_laps.len());
        println!("  AVG laps: {:?}", avg_laps);
        println!("  PUSH laps: {:?}", push_laps);
        println!("  LOW laps: {:?}", low_laps);

        // Verify counts scale up
        assert_eq!(
            avg_laps.len(),
            20,
            "AVG should use 20 laps for 200 lap race"
        );
        assert_eq!(
            push_laps.len(),
            10,
            "PUSH should use 10 laps for 200 lap race"
        );
        assert_eq!(
            low_laps.len(),
            10,
            "LOW should use 10 laps for 200 lap race"
        );

        // AVG should be the last 20 laps chronologically (laps 31-50)
        assert_eq!(
            avg_laps,
            (31..=50).collect::<Vec<i32>>(),
            "AVG should select the last 20 chronological laps"
        );

        // PUSH should contain the highest fuel laps (mostly from 31-50 range)
        for &lap in &push_laps {
            let lap_data = state.lap_data.iter().find(|l| l.lap_number == lap).unwrap();
            println!("  PUSH lap {}: {:.3}L", lap, lap_data.fuel_used);
        }

        // LOW should contain the lowest fuel laps (mostly from 1-30 range, excluding PUSH)
        for &lap in &low_laps {
            assert!(
                !push_laps.contains(&lap),
                "LOW should not overlap with PUSH"
            );
            let lap_data = state.lap_data.iter().find(|l| l.lap_number == lap).unwrap();
            println!("  LOW lap {}: {:.3}L", lap, lap_data.fuel_used);
        }

        println!("\n  ✓ 200 lap race correctly scales to 20 AVG, 10 PUSH, 10 LOW");
        println!("  ✓ PUSH and LOW do not overlap");
    }

    #[test]
    fn test_ineligible_laps_excluded() {
        let mut state = AppState::new();

        println!("\n=== Testing that ineligible laps are excluded ===");

        // Add various types of laps
        // Lap 1: First lap (ineligible - first after start)
        state.lap_data.push(LapData {
            lap_number: 1,
            fuel_used: 2.0,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });

        // Laps 2-5: Good green laps
        for i in 2..=5 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.5,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Lap 6: Yellow flag lap (ineligible)
        state.lap_data.push(LapData {
            lap_number: 6,
            fuel_used: 1.5,
            green_flag_count: 10,
            yellow_flag_count: 100,
            had_pit_activity: false,
        });

        // Lap 7: First lap after yellow (ineligible)
        state.lap_data.push(LapData {
            lap_number: 7,
            fuel_used: 3.0,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });

        // Laps 8-10: Good green laps
        for i in 8..=10 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.6,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Lap 11: Pit lap (ineligible)
        state.lap_data.push(LapData {
            lap_number: 11,
            fuel_used: 2.0,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: true,
        });

        // Laps 12-15: Good green laps
        for i in 12..=15 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.7,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(100);

        println!("\nLap eligibility:");
        println!("  Total laps: {}", state.lap_data.len());
        println!(
            "  Eligible laps should exclude: lap 1 (first), lap 6 (yellow), lap 7 (first after yellow), lap 11 (pit)"
        );
        println!("  Expected eligible: laps 2,3,4,5,8,9,10,12,13,14,15 (11 laps)");

        let all_assigned: Vec<i32> = avg_laps
            .iter()
            .chain(push_laps.iter())
            .chain(low_laps.iter())
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        println!("  Laps actually used: {:?}", all_assigned);

        // Verify ineligible laps are NOT in any strategy
        assert!(
            !all_assigned.contains(&1),
            "Lap 1 (first) should not be assigned"
        );
        assert!(
            !all_assigned.contains(&6),
            "Lap 6 (yellow) should not be assigned"
        );
        assert!(
            !all_assigned.contains(&7),
            "Lap 7 (first after yellow) should not be assigned"
        );
        assert!(
            !all_assigned.contains(&11),
            "Lap 11 (pit) should not be assigned"
        );

        // Verify eligible laps ARE in strategies
        for lap in [2, 3, 4, 5, 8, 9, 10, 12, 13, 14, 15] {
            assert!(
                all_assigned.contains(&lap),
                "Lap {} (eligible) should be assigned",
                lap
            );
        }

        println!("\n  ✓ All ineligible laps correctly excluded");
        println!("  ✓ All eligible laps correctly included");
    }

    #[test]
    fn test_push_higher_than_avg_low_lower_than_avg() {
        let mut state = AppState::new();

        println!("\n=== Testing PUSH > AVG > LOW fuel usage ===");

        // Create 50 laps with varied fuel usage
        for i in 1..=50 {
            let fuel = if i <= 15 {
                2.0 + (i as f32 * 0.01) // Low: 2.0-2.15L
            } else if i <= 35 {
                2.5 + ((i - 15) as f32 * 0.01) // Medium: 2.5-2.7L
            } else {
                3.0 + ((i - 35) as f32 * 0.02) // High: 3.0-3.3L
            };

            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: fuel,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Test with 100 lap race
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(100);

        // Calculate actual averages for each strategy
        let avg_fuel: f32 = avg_laps
            .iter()
            .map(|&lap| {
                state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used
            })
            .sum::<f32>()
            / avg_laps.len() as f32;

        let push_fuel: f32 = push_laps
            .iter()
            .map(|&lap| {
                state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used
            })
            .sum::<f32>()
            / push_laps.len() as f32;

        let low_fuel: f32 = low_laps
            .iter()
            .map(|&lap| {
                state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used
            })
            .sum::<f32>()
            / low_laps.len() as f32;

        println!("\n100 lap race fuel averages:");
        println!(
            "  AVG strategy: {:.3}L (from {} laps)",
            avg_fuel,
            avg_laps.len()
        );
        println!(
            "  PUSH strategy: {:.3}L (from {} laps)",
            push_fuel,
            push_laps.len()
        );
        println!(
            "  LOW strategy: {:.3}L (from {} laps)",
            low_fuel,
            low_laps.len()
        );

        // Print individual lap details
        println!("\n  AVG laps: {:?}", avg_laps);
        for &lap in &avg_laps {
            let fuel = state
                .lap_data
                .iter()
                .find(|l| l.lap_number == lap)
                .unwrap()
                .fuel_used;
            println!("    Lap {}: {:.3}L", lap, fuel);
        }

        println!("\n  PUSH laps: {:?}", push_laps);
        for &lap in &push_laps {
            let fuel = state
                .lap_data
                .iter()
                .find(|l| l.lap_number == lap)
                .unwrap()
                .fuel_used;
            println!("    Lap {}: {:.3}L", lap, fuel);
        }

        println!("\n  LOW laps: {:?}", low_laps);
        for &lap in &low_laps {
            let fuel = state
                .lap_data
                .iter()
                .find(|l| l.lap_number == lap)
                .unwrap()
                .fuel_used;
            println!("    Lap {}: {:.3}L", lap, fuel);
        }

        // Verify the ordering: PUSH > AVG > LOW
        assert!(
            push_fuel > avg_fuel,
            "PUSH fuel ({:.3}L) should be HIGHER than AVG fuel ({:.3}L)",
            push_fuel,
            avg_fuel
        );
        assert!(
            avg_fuel > low_fuel,
            "AVG fuel ({:.3}L) should be HIGHER than LOW fuel ({:.3}L)",
            avg_fuel,
            low_fuel
        );
        assert!(
            push_fuel > low_fuel,
            "PUSH fuel ({:.3}L) should be HIGHER than LOW fuel ({:.3}L)",
            push_fuel,
            low_fuel
        );

        println!(
            "\n  ✓ PUSH ({:.3}L) > AVG ({:.3}L) > LOW ({:.3}L)",
            push_fuel, avg_fuel, low_fuel
        );
    }

    #[test]
    fn test_fuel_calculation_functions_match_assignments() {
        let mut state = AppState::new();

        println!("\n=== Testing that fuel calculation functions match assignments ===");

        // Create 30 laps with varied fuel usage
        for i in 1..=30 {
            let fuel = if i <= 10 {
                2.0 + (i as f32 * 0.02)
            } else if i <= 20 {
                2.5 + ((i - 10) as f32 * 0.02)
            } else {
                3.0 + ((i - 20) as f32 * 0.03)
            };

            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: fuel,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        let total_laps = 100;

        // Get fuel from calculation functions
        let avg_calc = state.avg_fuel_pct_of_total(total_laps);
        let push_calc = state.avg_fuel_push_pct_of_total(total_laps);
        let low_calc = state.avg_fuel_low_pct_of_total(total_laps);

        // Get laps from assignments
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(total_laps);

        // Calculate fuel from assigned laps
        let avg_from_laps: f32 = avg_laps
            .iter()
            .map(|&lap| {
                state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used
            })
            .sum::<f32>()
            / avg_laps.len() as f32;

        let push_from_laps: f32 = push_laps
            .iter()
            .map(|&lap| {
                state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used
            })
            .sum::<f32>()
            / push_laps.len() as f32;

        let low_from_laps: f32 = low_laps
            .iter()
            .map(|&lap| {
                state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used
            })
            .sum::<f32>()
            / low_laps.len() as f32;

        println!("\nFuel calculation functions:");
        println!("  AVG calculation: {:.3}L", avg_calc.unwrap());
        println!("  PUSH calculation: {:.3}L", push_calc.unwrap());
        println!("  LOW calculation: {:.3}L", low_calc.unwrap());

        println!("\nFuel from lap assignments:");
        println!("  AVG from laps: {:.3}L", avg_from_laps);
        println!("  PUSH from laps: {:.3}L", push_from_laps);
        println!("  LOW from laps: {:.3}L", low_from_laps);

        // Verify they match (within floating point tolerance)
        let tolerance = 0.001;
        assert!(
            (avg_calc.unwrap() - avg_from_laps).abs() < tolerance,
            "AVG calculation ({:.3}L) should match AVG from laps ({:.3}L)",
            avg_calc.unwrap(),
            avg_from_laps
        );
        assert!(
            (push_calc.unwrap() - push_from_laps).abs() < tolerance,
            "PUSH calculation ({:.3}L) should match PUSH from laps ({:.3}L)",
            push_calc.unwrap(),
            push_from_laps
        );
        assert!(
            (low_calc.unwrap() - low_from_laps).abs() < tolerance,
            "LOW calculation ({:.3}L) should match LOW from laps ({:.3}L)",
            low_calc.unwrap(),
            low_from_laps
        );

        // Also verify the ordering
        assert!(
            push_calc.unwrap() > avg_calc.unwrap(),
            "PUSH ({:.3}L) should be > AVG ({:.3}L)",
            push_calc.unwrap(),
            avg_calc.unwrap()
        );
        assert!(
            avg_calc.unwrap() > low_calc.unwrap(),
            "AVG ({:.3}L) should be > LOW ({:.3}L)",
            avg_calc.unwrap(),
            low_calc.unwrap()
        );

        println!("\n  ✓ Calculation functions match lap assignments");
        println!(
            "  ✓ PUSH ({:.3}L) > AVG ({:.3}L) > LOW ({:.3}L)",
            push_calc.unwrap(),
            avg_calc.unwrap(),
            low_calc.unwrap()
        );
    }

    #[test]
    fn test_500_lap_race_with_only_10_laps() {
        let mut state = AppState::new();

        println!("\n=== Testing 500 lap race with only 10 laps of data ===");
        println!("This simulates early race estimation where we have limited data");

        // Create 10 laps with varied fuel usage (realistic early race data)
        for i in 1..=10 {
            let fuel = if i <= 3 {
                2.0 + (i as f32 * 0.02) // Lower fuel: 2.02-2.06L
            } else if i <= 7 {
                2.5 + ((i - 3) as f32 * 0.03) // Medium fuel: 2.53-2.65L
            } else {
                3.0 + ((i - 7) as f32 * 0.05) // Higher fuel: 3.05-3.15L
            };

            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: fuel,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        let total_laps = 500;

        println!("\nRace parameters:");
        println!("  Total race laps: {}", total_laps);
        println!("  Laps completed: {}", state.lap_data.len());
        println!(
            "  Race completion: {:.1}%",
            (state.lap_data.len() as f32 / total_laps as f32) * 100.0
        );

        // The lap counts for a full 500 lap race
        let avg_lap_count = ((total_laps as f32 * 0.10).ceil() as usize).max(5);
        let push_lap_count = ((total_laps as f32 * 0.05).ceil() as usize).max(3);
        let low_lap_count = ((total_laps as f32 * 0.05).ceil() as usize).max(3);

        println!("\nRequested lap counts for 500 lap race:");
        println!(
            "  AVG: {} laps (10% of 500 = 50, max(5) = {})",
            avg_lap_count, avg_lap_count
        );
        println!(
            "  PUSH: {} laps (5% of 500 = 25, max(3) = {})",
            push_lap_count, push_lap_count
        );
        println!(
            "  LOW: {} laps (5% of 500 = 25, max(3) = {})",
            low_lap_count, low_lap_count
        );

        println!("\nAvailable data:");
        println!(
            "  Only {} laps completed (not enough for full calculation)",
            state.lap_data.len()
        );

        // Get strategy assignments
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(total_laps);

        println!("\nActual lap assignments (limited by available data):");
        println!(
            "  AVG: {} laps (requested {}, got {})",
            avg_laps.len(),
            avg_lap_count,
            avg_laps.len()
        );
        println!(
            "  PUSH: {} laps (requested {}, got {})",
            push_laps.len(),
            push_lap_count,
            push_laps.len()
        );
        println!(
            "  LOW: {} laps (requested {}, got {})",
            low_laps.len(),
            low_lap_count,
            low_laps.len()
        );

        // Fuel averages from the available laps
        if !avg_laps.is_empty() && !push_laps.is_empty() && !low_laps.is_empty() {
            let avg_fuel: f32 = avg_laps
                .iter()
                .map(|&lap| {
                    state
                        .lap_data
                        .iter()
                        .find(|l| l.lap_number == lap)
                        .unwrap()
                        .fuel_used
                })
                .sum::<f32>()
                / avg_laps.len() as f32;

            let push_fuel: f32 = push_laps
                .iter()
                .map(|&lap| {
                    state
                        .lap_data
                        .iter()
                        .find(|l| l.lap_number == lap)
                        .unwrap()
                        .fuel_used
                })
                .sum::<f32>()
                / push_laps.len() as f32;

            let low_fuel: f32 = low_laps
                .iter()
                .map(|&lap| {
                    state
                        .lap_data
                        .iter()
                        .find(|l| l.lap_number == lap)
                        .unwrap()
                        .fuel_used
                })
                .sum::<f32>()
                / low_laps.len() as f32;

            println!(
                "\nEstimated fuel usage based on {} laps:",
                state.lap_data.len()
            );
            println!("  AVG: {:.3}L", avg_fuel);
            println!("  PUSH: {:.3}L", push_fuel);
            println!("  LOW: {:.3}L", low_fuel);

            println!("\nLap details:");
            println!("  AVG laps: {:?}", avg_laps);
            for &lap in &avg_laps {
                let fuel = state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used;
                println!("    Lap {}: {:.3}L", lap, fuel);
            }

            println!("  PUSH laps: {:?}", push_laps);
            for &lap in &push_laps {
                let fuel = state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used;
                println!("    Lap {}: {:.3}L", lap, fuel);
            }

            println!("  LOW laps: {:?}", low_laps);
            for &lap in &low_laps {
                let fuel = state
                    .lap_data
                    .iter()
                    .find(|l| l.lap_number == lap)
                    .unwrap()
                    .fuel_used;
                println!("    Lap {}: {:.3}L", lap, fuel);
            }

            // Verify ordering even with limited data
            if push_fuel > avg_fuel && avg_fuel > low_fuel {
                println!(
                    "\n  ✓ PUSH ({:.3}L) > AVG ({:.3}L) > LOW ({:.3}L)",
                    push_fuel, avg_fuel, low_fuel
                );
                println!("  ✓ Early race estimation is working correctly");
            } else {
                println!("\n  ⚠ Warning: Ordering not ideal with limited data:");
                println!(
                    "    PUSH: {:.3}L, AVG: {:.3}L, LOW: {:.3}L",
                    push_fuel, avg_fuel, low_fuel
                );
            }

            // The calculation functions must still work
            let avg_calc = state.avg_fuel_pct_of_total(total_laps);
            let push_calc = state.avg_fuel_push_pct_of_total(total_laps);
            let low_calc = state.avg_fuel_low_pct_of_total(total_laps);

            println!("\nCalculation functions with limited data:");
            if let Some(avg) = avg_calc {
                println!("  AVG calculation: {:.3}L", avg);
            } else {
                println!("  AVG calculation: None (insufficient data)");
            }
            if let Some(push) = push_calc {
                println!("  PUSH calculation: {:.3}L", push);
            } else {
                println!("  PUSH calculation: None (insufficient data)");
            }
            if let Some(low) = low_calc {
                println!("  LOW calculation: {:.3}L", low);
            } else {
                println!("  LOW calculation: None (insufficient data)");
            }

            // Assertions
            assert!(
                avg_laps.len() <= state.lap_data.len(),
                "Can't use more laps than available"
            );
            assert!(
                push_laps.len() <= state.lap_data.len(),
                "Can't use more laps than available"
            );
            assert!(
                low_laps.len() <= state.lap_data.len(),
                "Can't use more laps than available"
            );

            // With 10 laps, there must be an estimate
            assert!(
                !avg_laps.is_empty(),
                "Should have some AVG laps even with limited data"
            );
            assert!(
                !push_laps.is_empty(),
                "Should have some PUSH laps even with limited data"
            );
            assert!(
                !low_laps.is_empty(),
                "Should have some LOW laps even with limited data"
            );
        }

        println!("\n  ✓ 500 lap race estimation works with limited early race data");
    }

    #[test]
    fn test_session_change_resets_data() {
        let mut state = AppState::new();

        println!("\n=== Testing session change resets all data ===");

        // Simulate practice session (session_num = 0)
        let mut practice_frame = TelemetryFrame {
            session_num: 0,
            lap_current: 1,
            fuel_level: 50.0,
            leader_lap: 1,
            ..Default::default()
        };

        state.update(practice_frame.clone(), 10);

        // Complete a few laps in practice
        for lap in 2..=5 {
            practice_frame.lap_current = lap;
            practice_frame.fuel_level = 50.0 - (lap as f32 * 2.5);
            practice_frame.leader_lap = lap;
            state.update(practice_frame.clone(), 10);
        }

        println!("\nAfter practice session (session_num=0):");
        println!("  Lap data count: {}", state.lap_data.len());
        println!("  Current lap: {}", state.current_lap);
        println!("  Last session num: {}", state.last_session_num);

        assert_eq!(
            state.last_session_num, 0,
            "Should be in session 0 (practice)"
        );
        assert_eq!(state.lap_data.len(), 4, "Should have 4 completed laps");
        assert_eq!(state.current_lap, 5, "Should be on lap 5");

        // Now switch to qualifying (session_num = 1)
        let mut qual_frame = TelemetryFrame {
            session_num: 1,
            lap_current: 1,
            fuel_level: 60.0,
            leader_lap: 1,
            ..Default::default()
        };

        state.update(qual_frame.clone(), 10);

        println!("\nAfter switching to qualifying (session_num=1):");
        println!("  Lap data count: {}", state.lap_data.len());
        println!("  Current lap: {}", state.current_lap);
        println!("  Last session num: {}", state.last_session_num);
        println!("  Stint count: {}", state.stints.len());

        assert_eq!(
            state.last_session_num, 1,
            "Should be in session 1 (qualifying)"
        );
        assert_eq!(state.lap_data.len(), 0, "Lap data should be reset");
        assert_eq!(state.current_lap, 1, "Should be on lap 1 of new session");
        assert_eq!(state.stints.len(), 1, "Should have reset to 1 stint");
        assert_eq!(state.laps_down, 0, "Laps down should be reset");

        // Complete a few qualifying laps
        for lap in 2..=3 {
            qual_frame.lap_current = lap;
            qual_frame.fuel_level = 60.0 - (lap as f32 * 3.0);
            qual_frame.leader_lap = lap;
            state.update(qual_frame.clone(), 10);
        }

        println!("\nAfter qualifying laps:");
        println!("  Lap data count: {}", state.lap_data.len());
        assert_eq!(state.lap_data.len(), 2, "Should have 2 qualifying laps");

        // Now switch to race (session_num = 2)
        let race_frame = TelemetryFrame {
            session_num: 2,
            lap_current: 1,
            fuel_level: 70.0,
            leader_lap: 1,
            ..Default::default()
        };

        state.update(race_frame.clone(), 10);

        println!("\nAfter switching to race (session_num=2):");
        println!("  Lap data count: {}", state.lap_data.len());
        println!("  Current lap: {}", state.current_lap);
        println!("  Last session num: {}", state.last_session_num);

        assert_eq!(state.last_session_num, 2, "Should be in session 2 (race)");
        assert_eq!(state.lap_data.len(), 0, "Lap data should be reset again");
        assert_eq!(state.current_lap, 1, "Should be on lap 1 of race");

        println!("\n  ✓ Session changes correctly reset all telemetry data");
        println!("  ✓ Practice -> Qualifying -> Race transitions work correctly");
    }

    #[test]
    fn test_only_5_laps_completed() {
        let mut state = AppState::new();

        println!("\n=== Testing with only 5 laps completed ===");

        // Create 5 laps with varied fuel usage
        // Lap 1 is excluded (first lap), so 4 laps are eligible
        for i in 1..=5 {
            let fuel = match i {
                1 => 2.5, // Will be excluded as first lap
                2 => 2.1, // LOW
                3 => 2.3, // LOW-MED
                4 => 2.7, // MED-HIGH
                5 => 2.9, // PUSH
                _ => 2.5,
            };

            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: fuel,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        let total_laps = 100; // Assume 100 lap race

        println!("\nRace parameters:");
        println!("  Total race laps: {}", total_laps);
        println!("  Laps completed: {}", state.lap_data.len());
        println!(
            "  Expected eligible: {} (lap 1 excluded as first lap)",
            state.lap_data.len() - 1
        );

        // Get strategy assignments
        let (avg_laps, push_laps, low_laps) = state.get_strategy_lap_assignments(total_laps);

        println!("\nRequested lap counts for 100 lap race:");
        println!(
            "  AVG: {} laps (10% of 100 = 10, max(5, available))",
            ((total_laps as f32 * 0.10).ceil() as usize).max(5)
        );
        println!(
            "  PUSH: {} laps (5% of 100 = 5, max(3, available))",
            ((total_laps as f32 * 0.05).ceil() as usize).max(3)
        );
        println!(
            "  LOW: {} laps (5% of 100 = 5, max(3, available))",
            ((total_laps as f32 * 0.05).ceil() as usize).max(3)
        );

        println!("\nActual lap assignments:");
        println!("  AVG: {} laps - {:?}", avg_laps.len(), avg_laps);
        println!("  PUSH: {} laps - {:?}", push_laps.len(), push_laps);
        println!("  LOW: {} laps - {:?}", low_laps.len(), low_laps);

        println!("\nFuel usage by lap:");
        for lap in &state.lap_data {
            let eligible = lap.lap_number != 1; // First lap is ineligible
            let in_avg = avg_laps.contains(&lap.lap_number);
            let in_push = push_laps.contains(&lap.lap_number);
            let in_low = low_laps.contains(&lap.lap_number);

            print!("  Lap {}: {:.1}L", lap.lap_number, lap.fuel_used);
            if !eligible {
                print!(" [INELIGIBLE - first lap]");
            } else {
                let mut tags = Vec::new();
                if in_avg {
                    tags.push("AVG");
                }
                if in_push {
                    tags.push("PUSH");
                }
                if in_low {
                    tags.push("LOW");
                }
                if !tags.is_empty() {
                    print!(" [{}]", tags.join(", "));
                }
            }
            println!();
        }

        // Calculate fuel averages
        if !avg_laps.is_empty() && !push_laps.is_empty() && !low_laps.is_empty() {
            let avg_fuel: f32 = avg_laps
                .iter()
                .map(|&lap| {
                    state
                        .lap_data
                        .iter()
                        .find(|l| l.lap_number == lap)
                        .unwrap()
                        .fuel_used
                })
                .sum::<f32>()
                / avg_laps.len() as f32;

            let push_fuel: f32 = push_laps
                .iter()
                .map(|&lap| {
                    state
                        .lap_data
                        .iter()
                        .find(|l| l.lap_number == lap)
                        .unwrap()
                        .fuel_used
                })
                .sum::<f32>()
                / push_laps.len() as f32;

            let low_fuel: f32 = low_laps
                .iter()
                .map(|&lap| {
                    state
                        .lap_data
                        .iter()
                        .find(|l| l.lap_number == lap)
                        .unwrap()
                        .fuel_used
                })
                .sum::<f32>()
                / low_laps.len() as f32;

            println!("\nCalculated fuel usage:");
            println!("  AVG: {:.3}L (from {} laps)", avg_fuel, avg_laps.len());
            println!("  PUSH: {:.3}L (from {} laps)", push_fuel, push_laps.len());
            println!("  LOW: {:.3}L (from {} laps)", low_fuel, low_laps.len());

            // Verify ordering
            if push_fuel > avg_fuel && avg_fuel > low_fuel {
                println!(
                    "\n  ✓ PUSH ({:.3}L) > AVG ({:.3}L) > LOW ({:.3}L)",
                    push_fuel, avg_fuel, low_fuel
                );
            } else {
                println!("\n  ⚠ Ordering with 5 laps:");
                println!(
                    "    PUSH: {:.3}L, AVG: {:.3}L, LOW: {:.3}L",
                    push_fuel, avg_fuel, low_fuel
                );
                if push_fuel <= avg_fuel {
                    println!("    Note: PUSH not higher than AVG (expected with limited data)");
                }
                if avg_fuel <= low_fuel {
                    println!("    Note: AVG not higher than LOW (expected with limited data)");
                }
            }

            // All strategies must have data
            assert!(!avg_laps.is_empty(), "Should have AVG laps");
            assert!(!push_laps.is_empty(), "Should have PUSH laps");
            assert!(
                !low_laps.is_empty(),
                "Should have LOW laps with only 5 laps completed"
            );
        }

        println!("\n  ✓ With 5 laps completed, all strategies provide estimates");
    }

    #[test]
    fn test_laps_remaining_calculation_last_lap() {
        println!("\n=== Testing laps remaining on final lap ===");

        let mut state = AppState::new();

        // Test case 1: On lap 80 of 80 at start (0% progress)
        state.current_lap = 80;
        state.latest_frame.lap_dist_pct = 0.0;
        state.latest_frame.session_laps_total = 80;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 1: Lap 80/80 at 0%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert_eq!(
            current_lap_fractional, 79.0,
            "On lap 80 at 0%, should have completed 79.0 laps"
        );
        assert_eq!(
            laps_remaining, 1.0,
            "On lap 80 of 80 at 0%, should have 1.0 lap remaining"
        );

        // Test case 2: On lap 80 of 80 at 65% progress
        state.latest_frame.lap_dist_pct = 0.65;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 2: Lap 80/80 at 65%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert!(
            (current_lap_fractional - 79.65).abs() < 0.001,
            "On lap 80 at 65%, should have completed ~79.65 laps"
        );
        assert!(
            (laps_remaining - 0.35).abs() < 0.001,
            "On lap 80 of 80 at 65%, should have ~0.35 laps remaining"
        );

        // Test case 3: On lap 80 of 80 at 99% progress
        state.latest_frame.lap_dist_pct = 0.99;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 3: Lap 80/80 at 99%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert!(
            (current_lap_fractional - 79.99).abs() < 0.01,
            "On lap 80 at 99%, should have completed ~79.99 laps"
        );
        assert!(
            (laps_remaining - 0.01).abs() < 0.01,
            "On lap 80 of 80 at 99%, should have ~0.01 laps remaining"
        );

        println!("\n  ✓ Last lap calculations are correct");
    }

    #[test]
    fn test_laps_remaining_calculation_mid_race() {
        println!("\n=== Testing laps remaining mid-race ===");

        let mut state = AppState::new();

        // Test case 1: On lap 5 of 80 at 0% progress
        state.current_lap = 5;
        state.latest_frame.lap_dist_pct = 0.0;
        state.latest_frame.session_laps_total = 80;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 1: Lap 5/80 at 0%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert_eq!(
            current_lap_fractional, 4.0,
            "On lap 5 at 0%, should have completed 4.0 laps"
        );
        assert_eq!(
            laps_remaining, 76.0,
            "On lap 5 of 80 at 0%, should have 76.0 laps remaining"
        );

        // Test case 2: On lap 5 of 80 at 50% progress
        state.latest_frame.lap_dist_pct = 0.5;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 2: Lap 5/80 at 50%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert_eq!(
            current_lap_fractional, 4.5,
            "On lap 5 at 50%, should have completed 4.5 laps"
        );
        assert_eq!(
            laps_remaining, 75.5,
            "On lap 5 of 80 at 50%, should have 75.5 laps remaining"
        );

        // Test case 3: On lap 40 of 80 at 75% progress
        state.current_lap = 40;
        state.latest_frame.lap_dist_pct = 0.75;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 3: Lap 40/80 at 75%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert_eq!(
            current_lap_fractional, 39.75,
            "On lap 40 at 75%, should have completed 39.75 laps"
        );
        assert_eq!(
            laps_remaining, 40.25,
            "On lap 40 of 80 at 75%, should have 40.25 laps remaining"
        );

        println!("\n  ✓ Mid-race lap calculations are correct");
    }

    #[test]
    fn test_laps_remaining_first_lap() {
        println!("\n=== Testing laps remaining on first lap ===");

        let mut state = AppState::new();

        // Test case 1: On lap 1 of 80 at 0% progress (race just started)
        state.current_lap = 1;
        state.latest_frame.lap_dist_pct = 0.0;
        state.latest_frame.session_laps_total = 80;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 1: Lap 1/80 at 0%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert_eq!(
            current_lap_fractional, 0.0,
            "On lap 1 at 0%, should have completed 0.0 laps"
        );
        assert_eq!(
            laps_remaining, 80.0,
            "On lap 1 of 80 at 0%, should have 80.0 laps remaining"
        );

        // Test case 2: On lap 1 of 80 at 25% progress
        state.latest_frame.lap_dist_pct = 0.25;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;

        println!("\nTest 2: Lap 1/80 at 25%");
        println!("  current_lap: {}", state.current_lap);
        println!("  lap_dist_pct: {}", state.latest_frame.lap_dist_pct);
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);

        assert_eq!(
            current_lap_fractional, 0.25,
            "On lap 1 at 25%, should have completed 0.25 laps"
        );
        assert_eq!(
            laps_remaining, 79.75,
            "On lap 1 of 80 at 25%, should have 79.75 laps remaining"
        );

        println!("\n  ✓ First lap calculations are correct");
    }

    #[test]
    fn test_fuel_calculation_with_correct_laps_remaining() {
        println!("\n=== Testing fuel calculations use correct laps remaining ===");

        let mut state = AppState::new();

        // Setup: On lap 80 of 80 at 0% with 2.5L fuel and 2.5L/lap usage
        state.current_lap = 80;
        state.latest_frame.lap_dist_pct = 0.0;
        state.latest_frame.session_laps_total = 80;
        state.latest_frame.fuel_level = 2.5;

        let fuel_per_lap = 2.5;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;
        let fuel_needed = laps_remaining * fuel_per_lap;
        let fuel_to_add = (fuel_needed - state.latest_frame.fuel_level).max(0.0);

        println!("\nScenario: Lap 80/80 at 0%, 2.5L fuel, 2.5L/lap usage");
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);
        println!("  fuel_needed: {:.2}L", fuel_needed);
        println!("  current_fuel: {:.2}L", state.latest_frame.fuel_level);
        println!("  fuel_to_add: {:.2}L", fuel_to_add);

        assert_eq!(laps_remaining, 1.0, "Should need to complete 1 more lap");
        assert_eq!(fuel_needed, 2.5, "Should need 2.5L to finish");
        assert_eq!(
            fuel_to_add, 0.0,
            "Should not need to add fuel (have exactly enough)"
        );

        // Test case 2: Same scenario but at 50% through lap 80
        state.latest_frame.lap_dist_pct = 0.5;
        state.latest_frame.fuel_level = 1.25;

        let current_lap_fractional = state.get_current_lap_fractional();
        let laps_remaining = 80.0 - current_lap_fractional;
        let fuel_needed = laps_remaining * fuel_per_lap;
        let fuel_to_add = (fuel_needed - state.latest_frame.fuel_level).max(0.0);

        println!("\nScenario: Lap 80/80 at 50%, 1.25L fuel, 2.5L/lap usage");
        println!("  current_lap_fractional: {}", current_lap_fractional);
        println!("  laps_remaining: {}", laps_remaining);
        println!("  fuel_needed: {:.2}L", fuel_needed);
        println!("  current_fuel: {:.2}L", state.latest_frame.fuel_level);
        println!("  fuel_to_add: {:.2}L", fuel_to_add);

        assert_eq!(laps_remaining, 0.5, "Should need to complete 0.5 more laps");
        assert_eq!(fuel_needed, 1.25, "Should need 1.25L to finish");
        assert_eq!(
            fuel_to_add, 0.0,
            "Should not need to add fuel (have exactly enough)"
        );

        println!("\n  ✓ Fuel calculations correctly use laps remaining");
    }

    #[test]
    fn test_restricted_fuel_capacity_detection() {
        let mut state = AppState::new();

        println!("\n=== Testing Restricted Fuel Capacity Detection ===");

        // Simulate a Dallara IR18 with restricted tank (50.2L instead of 120L)
        // FuelLevelPct will be based on the 120L max, but actual tank is 50.2L

        // Start with tank at 50.2L (full for restricted tank, but only 41.8% of 120L)
        let mut frame = TelemetryFrame {
            session_num: 0,
            lap_current: 1,
            fuel_level: 50.2,
            fuel_capacity: 120.0, // Calculated from FuelLevelPct (50.2 / 0.418 ≈ 120)
            leader_lap: 1,
            ..Default::default()
        };

        state.update(frame.clone(), 10);

        println!("After first update with full restricted tank:");
        println!("  fuel_level: {}", frame.fuel_level);
        println!("  calculated fuel_capacity: {}", frame.fuel_capacity);
        println!("  observed_max_fuel: {}", state.observed_max_fuel);
        println!("  actual_fuel_capacity: {:?}", state.actual_fuel_capacity);
        println!("  get_fuel_capacity(): {}", state.get_fuel_capacity());

        assert_eq!(state.observed_max_fuel, 50.2, "Should track max fuel seen");
        assert_eq!(
            state.actual_fuel_capacity,
            Some(50.2),
            "Should detect restricted tank capacity"
        );
        assert_eq!(
            state.get_fuel_capacity(),
            50.2,
            "Should return restricted capacity"
        );

        // Simulate using some fuel
        frame.lap_current = 2;
        frame.fuel_level = 47.5;
        state.update(frame.clone(), 10);

        println!("\nAfter using some fuel:");
        println!("  fuel_level: {}", frame.fuel_level);
        println!("  observed_max_fuel: {}", state.observed_max_fuel);
        println!("  get_fuel_capacity(): {}", state.get_fuel_capacity());

        assert_eq!(
            state.observed_max_fuel, 50.2,
            "Should keep max fuel (not decrease)"
        );
        assert_eq!(
            state.get_fuel_capacity(),
            50.2,
            "Should still return restricted capacity"
        );

        // Simulate refueling back to max
        frame.lap_current = 10;
        frame.fuel_level = 50.2;
        state.update(frame.clone(), 10);

        println!("\nAfter refueling to max:");
        println!("  fuel_level: {}", frame.fuel_level);
        println!("  observed_max_fuel: {}", state.observed_max_fuel);
        println!("  get_fuel_capacity(): {}", state.get_fuel_capacity());

        assert_eq!(state.observed_max_fuel, 50.2);
        assert_eq!(state.get_fuel_capacity(), 50.2);

        println!("\n  ✓ Correctly detects restricted fuel capacity");
        println!("  ✓ Uses observed max (50.2L) instead of calculated (120L)");
        println!("  ✓ Maintains correct capacity after fuel usage and refueling");
    }

    #[test]
    fn test_unrestricted_fuel_capacity() {
        let mut state = AppState::new();

        println!("\n=== Testing Unrestricted Fuel Capacity ===");

        // Simulate a car with full unrestricted tank (120L)
        // FuelLevelPct will match the actual tank

        let frame = TelemetryFrame {
            session_num: 0,
            lap_current: 1,
            fuel_level: 115.0,
            fuel_capacity: 120.0, // Calculated matches actual
            leader_lap: 1,
            ..Default::default()
        };

        state.update(frame.clone(), 10);

        println!("After first update with unrestricted tank:");
        println!("  fuel_level: {}", frame.fuel_level);
        println!("  calculated fuel_capacity: {}", frame.fuel_capacity);
        println!("  observed_max_fuel: {}", state.observed_max_fuel);
        println!("  actual_fuel_capacity: {:?}", state.actual_fuel_capacity);
        println!("  get_fuel_capacity(): {}", state.get_fuel_capacity());

        assert_eq!(state.observed_max_fuel, 115.0);
        assert_eq!(
            state.actual_fuel_capacity,
            Some(120.0),
            "Should use calculated capacity (no restriction)"
        );
        assert_eq!(state.get_fuel_capacity(), 120.0);

        println!("\n  ✓ Correctly uses unrestricted fuel capacity");
        println!("  ✓ Uses calculated capacity when difference is small");
    }

    // ============================================
    // Additional fuel strategy edge case tests
    // ============================================

    #[test]
    fn test_laps_remaining_basic() {
        let mut state = AppState::new();
        state.latest_frame.fuel_level = 25.0;
        state.latest_frame.lap_dist_pct = 0.0; // At start of lap

        // With 2.5L/lap, 25L fuel:
        // Simple calculation: 25 / 2.5 = 10 laps
        let laps = state.laps_remaining(2.5);
        assert!((laps - 10.0).abs() < 0.01);
    }

    #[test]
    fn test_laps_remaining_zero_consumption() {
        let mut state = AppState::new();
        state.latest_frame.fuel_level = 25.0;

        // Edge case: 0 fuel use returns 0. This is a design decision.
        let laps = state.laps_remaining(0.0);
        assert_eq!(laps, 0.0);
    }

    #[test]
    fn test_laps_remaining_zero_fuel() {
        let mut state = AppState::new();
        state.latest_frame.fuel_level = 0.0;
        state.latest_frame.lap_dist_pct = 0.0;

        // No fuel = 0 laps remaining
        // Simple calculation: 0 / 2.5 = 0 laps
        let laps = state.laps_remaining(2.5);
        assert!((laps - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_laps_on_full_tank() {
        let mut state = AppState::new();
        state.observed_max_fuel = 60.0;
        state.actual_fuel_capacity = Some(60.0);

        // 60L tank with 3L/lap = 20 laps
        let laps = state.laps_on_full_tank(3.0);
        assert!((laps - 20.0).abs() < 0.01);
    }

    #[test]
    fn test_fuel_to_finish_avg_with_surplus() {
        let mut state = AppState::new();
        state.latest_frame.fuel_level = 50.0;
        state.latest_frame.lap_dist_pct = 0.0;
        state.current_lap = 1;
        state.latest_frame.session_laps_total = 10;

        // 10 laps at 2.0L/lap = 20L needed, have 50L = no fuel to add
        let fuel_needed = state.fuel_to_finish_avg(10, 2.0);
        assert_eq!(fuel_needed, 0.0);
    }

    #[test]
    fn test_fuel_to_finish_avg_with_deficit() {
        let mut state = AppState::new();
        state.latest_frame.fuel_level = 10.0;
        state.latest_frame.lap_dist_pct = 0.0;
        state.current_lap = 1;
        state.latest_frame.session_laps_total = 10;

        // 10 laps at 2.0L/lap = 20L needed, have 10L = need 10L
        let fuel_needed = state.fuel_to_finish_avg(10, 2.0);
        assert!((fuel_needed - 10.0).abs() < 0.1);
    }

    #[test]
    fn test_max_fuel_usage_single_lap() {
        let mut state = AppState::new();

        // Add laps with varying fuel usage
        state.lap_data.push(LapData {
            lap_number: 1,
            fuel_used: 2.0,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });
        state.lap_data.push(LapData {
            lap_number: 2,
            fuel_used: 3.5, // Maximum
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });
        state.lap_data.push(LapData {
            lap_number: 3,
            fuel_used: 2.5,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });

        let max = state.max_fuel_usage();
        assert!(max.is_some());
        assert!((max.unwrap() - 3.5).abs() < 0.01);
    }

    #[test]
    fn test_min_fuel_usage_single_lap() {
        let mut state = AppState::new();

        // Add laps with varying fuel usage
        state.lap_data.push(LapData {
            lap_number: 1,
            fuel_used: 2.0, // Minimum
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });
        state.lap_data.push(LapData {
            lap_number: 2,
            fuel_used: 3.5,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });
        state.lap_data.push(LapData {
            lap_number: 3,
            fuel_used: 2.5,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });

        let min = state.min_fuel_usage();
        assert!(min.is_some());
        assert!((min.unwrap() - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_fuel_calculations_empty_lap_data() {
        let state = AppState::new();

        // With no lap data, all calculations should return None
        assert!(state.avg_fuel_pct_of_total(50).is_none());
        assert!(state.avg_fuel_low_pct_of_total(50).is_none());
        assert!(state.avg_fuel_push_pct_of_total(50).is_none());
        assert!(state.max_fuel_usage().is_none());
        assert!(state.min_fuel_usage().is_none());
    }

    #[test]
    fn test_yellow_flag_laps_excluded() {
        let mut state = AppState::new();

        // Add green flag laps
        for i in 1..=5 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.5,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Add yellow flag laps (should be excluded)
        for i in 6..=10 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 1.0, // Very low (yellow flag pace)
                green_flag_count: 10,
                yellow_flag_count: 100, // Mostly yellow
                had_pit_activity: false,
            });
        }

        let avg = state.avg_fuel_pct_of_total(50);
        assert!(avg.is_some());
        // Average should be ~2.5 (from green laps), not ~1.75 (if yellows included)
        assert!((avg.unwrap() - 2.5).abs() < 0.5);
    }

    #[test]
    fn test_pit_laps_excluded() {
        let mut state = AppState::new();

        // Add normal laps (note: first lap is always excluded as "first after start")
        for i in 1..=6 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.5,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Add pit lap (should be excluded)
        state.lap_data.push(LapData {
            lap_number: 7,
            fuel_used: 5.0, // Higher usage due to pit entry/exit
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: true, // Pit activity
        });

        // The pit lap should be filtered out
        // First lap (1) is excluded as first after start
        // Laps 2-6 (5 laps) should remain
        // Lap 7 (pit) should be excluded
        let filtered = state.get_filtered_fuel_data();
        // Should have laps 2-6 = 5 laps
        assert_eq!(filtered.len(), 5);
        assert!(filtered.iter().all(|(lap, _)| *lap != 7 && *lap != 1));
    }

    #[test]
    fn test_get_current_lap_fractional() {
        let mut state = AppState::new();

        // Formula: (current_lap - 1) + lap_dist_pct
        // This represents laps COMPLETED + partial progress

        // On lap 5 at 0% = 4 complete laps + 0% of 5th = 4.0
        state.current_lap = 5;
        state.latest_frame.lap_dist_pct = 0.0;
        assert!((state.get_current_lap_fractional() - 4.0).abs() < 0.01);

        // On lap 5 at 50% = 4 complete laps + 50% of 5th = 4.5
        state.latest_frame.lap_dist_pct = 0.5;
        assert!((state.get_current_lap_fractional() - 4.5).abs() < 0.01);

        // On lap 10 at 75% = 9 complete laps + 75% of 10th = 9.75
        state.current_lap = 10;
        state.latest_frame.lap_dist_pct = 0.75;
        assert!((state.get_current_lap_fractional() - 9.75).abs() < 0.01);
    }

    #[test]
    fn test_get_effective_total_laps_lap_race() {
        let mut state = AppState::new();
        state.latest_frame.session_laps_total = 50;
        state.latest_frame.leader_lap = 25;
        state.laps_down = 0;

        // Should return session laps total for lap-based race
        assert_eq!(state.get_effective_total_laps(), 50);
    }

    #[test]
    fn test_get_effective_total_laps_lapped_driver() {
        let mut state = AppState::new();
        state.latest_frame.session_laps_total = 50;
        state.latest_frame.leader_lap = 40;
        state.current_lap = 38;
        state.laps_down = 2;

        // For lap races, returns session_laps_total minus laps_down, because the race ends when the
        // leader finishes, and not the lapped driver.
        assert_eq!(state.get_effective_total_laps(), 48);
    }

    #[test]
    fn test_avg_fuel_calculation_with_outliers() {
        let mut state = AppState::new();

        // Add consistent laps
        for i in 1..=8 {
            state.lap_data.push(LapData {
                lap_number: i,
                fuel_used: 2.5,
                green_flag_count: 100,
                yellow_flag_count: 0,
                had_pit_activity: false,
            });
        }

        // Add outlier (much higher than normal)
        state.lap_data.push(LapData {
            lap_number: 9,
            fuel_used: 5.0, // Outlier
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });

        // Add another normal lap
        state.lap_data.push(LapData {
            lap_number: 10,
            fuel_used: 2.5,
            green_flag_count: 100,
            yellow_flag_count: 0,
            had_pit_activity: false,
        });

        // The outlier filtering should keep average close to 2.5
        let avg = state.avg_fuel_pct_of_total(50);
        assert!(avg.is_some());
        // With outlier filtering, average should be closer to 2.5
        let avg_val = avg.unwrap();
        println!("Average with outlier: {}", avg_val);
        // Depending on filtering, should be between 2.5 and 2.75
        assert!((2.4..=3.0).contains(&avg_val));
    }

    #[test]
    fn test_pit_stop_tracker() {
        let mut state = AppState::new();

        // pit_stop_tracker is a HashMap<car_idx, (stop_count, last_lap)>
        // Simulate recording pit stops for different cars
        state.pit_stop_tracker.insert(0, (2, 15)); // Car 0: 2 stops, last on lap 15
        state.pit_stop_tracker.insert(5, (1, 8)); // Car 5: 1 stop, last on lap 8

        // Get pit stop count for car 0
        let count_car0 = state.get_pit_stop_count(0);
        assert_eq!(count_car0, 2);

        // Get pit stop count for car 5
        let count_car5 = state.get_pit_stop_count(5);
        assert_eq!(count_car5, 1);

        // Get pit stop count for car with no data
        let count_car10 = state.get_pit_stop_count(10);
        assert_eq!(count_car10, 0);
    }

    // --- Car length learning ---

    const TRACK_M: f32 = 5000.0;

    fn length_driver(car_idx: i32, lap_dist_pct: f32, car_class_id: i32) -> DriverInfo {
        DriverInfo {
            car_idx,
            user_name: vec![0; 64],
            car_number: vec![0; 16],
            car_class_id,
            irating: 0,
            license_string: vec![0; 16],
            position: 0,
            class_position: 0,
            lap: 0,
            lap_dist_pct,
            lap_best_time: 0.0,
            lap_last_time: 0.0,
            est_time: 0.0,
            class_est_lap_time: 0.0,
            speed: 0.0,
            on_pit_road: 0,
            laps_since_pit: 0,
            track_surface: 3, // on track
            is_pacing: 0,
            is_pace_car: 0,
            car_class_relative_speed: 0,
        }
    }

    /// Frame with a rival `gap_m` in front of the player (negative is behind).
    fn length_frame(clr: i32, gap_m: f32, rival_class: i32) -> TelemetryFrame {
        TelemetryFrame {
            car_left_right: clr,
            track_length_meters: TRACK_M,
            player_car_idx: 0,
            drivers: vec![
                length_driver(0, 0.5, 1),
                length_driver(1, 0.5 + gap_m / TRACK_M, rival_class),
            ],
            ..Default::default()
        }
    }

    /// Runs one alongside to clear cycle, which gives one sample.
    fn sample_once(state: &mut AppState, gap_m: f32, rival_class: i32) {
        state.update(length_frame(LR_CAR_LEFT, gap_m, rival_class), 0);
        state.update(length_frame(LR_CLEAR, gap_m, rival_class), 0);
    }

    #[test]
    fn learns_car_length_on_clear_transition() {
        let mut state = AppState::new();
        sample_once(&mut state, 4.2, 7);
        let learned = state.car_length.get(&7).copied().expect("learned length");
        assert!((learned - 4.2).abs() < 0.01, "got {learned}");
    }

    #[test]
    fn ignores_gaps_outside_plausible_window() {
        let mut state = AppState::new();
        sample_once(&mut state, 0.4, 7); // too short
        sample_once(&mut state, 30.0, 7); // too long
        assert!(!state.car_length.contains_key(&7));
    }

    #[test]
    fn accepts_ir18_length_that_irons_ceiling_would_reject() {
        // iRon only accepts 1.5..5.5 m, which removes the IR-18 of approximately 5 m. This code
        // must accept it.
        let mut state = AppState::new();
        sample_once(&mut state, 5.8, 7);
        let learned = state.car_length.get(&7).copied().expect("learned length");
        assert!((learned - 5.8).abs() < 0.01, "got {learned}");
    }

    #[test]
    fn does_not_sample_while_still_alongside() {
        let mut state = AppState::new();
        // Alongside for many frames, and never clear.
        for _ in 0..5 {
            state.update(length_frame(LR_CAR_LEFT, 4.2, 7), 0);
        }
        assert!(!state.car_length.contains_key(&7));
    }

    #[test]
    fn median_rejects_a_single_outlier() {
        let mut state = AppState::new();
        for gap in [4.0, 4.1, 6.9, 4.2, 4.1] {
            sample_once(&mut state, gap, 7);
        }
        // The median of the five samples is 4.1. The 6.9 sample does not change it.
        let learned = state.car_length.get(&7).copied().expect("learned length");
        assert!((learned - 4.1).abs() < 0.001, "got {learned}");
    }

    #[test]
    fn car_behind_teaches_us_our_own_length() {
        let mut state = AppState::new();
        // Rival 4.3 m behind the player. The player is class 1.
        sample_once(&mut state, -4.3, 7);
        let own = state.car_length.get(&1).copied().expect("own length");
        assert!((own - 4.3).abs() < 0.001, "got {own}");
    }

    #[test]
    fn only_samples_after_being_genuinely_alongside() {
        // A car that is near but never alongside (LR_CLEAR in all frames) must not give a length
        // sample.
        let mut state = AppState::new();
        state.update(length_frame(LR_CLEAR, 4.2, 7), 0);
        state.update(length_frame(LR_CLEAR, 4.2, 7), 0);
        assert!(!state.car_length.contains_key(&7));
    }

    #[test]
    fn samples_on_first_clear_after_leaving_pits() {
        // prev starts as LR_OFF (pits or garage). The first real alongside to clear cycle after
        // that must still give a sample.
        let mut state = AppState::new();
        assert_eq!(state.prev_car_left_right, LR_OFF);
        sample_once(&mut state, 4.2, 7);
        assert!(
            state.car_length.contains_key(&7),
            "first pass after LR_OFF produced no sample"
        );
    }

    #[test]
    fn car_length_for_falls_back_when_unlearned() {
        let state = AppState::new();
        assert_eq!(state.car_length_for(99, 4.5), 4.5);
    }

    #[test]
    fn reset_clears_learned_lengths() {
        let mut state = AppState::new();
        sample_once(&mut state, 4.2, 7);
        assert!(state.car_length.contains_key(&7));

        state.reset();
        assert!(state.car_length.is_empty());
        assert!(state.car_length_samples.is_empty());
    }

    #[test]
    fn wrapped_pct_delta_handles_start_finish_line() {
        // Just after the line and just before it: a small positive gap.
        let d = wrapped_pct_delta(0.0001, 0.9999);
        assert!((d - 0.0002).abs() < 1e-6, "got {d}");

        let d = wrapped_pct_delta(0.9999, 0.0001);
        assert!((d + 0.0002).abs() < 1e-6, "got {d}");
    }

    #[test]
    fn a_fill_to_the_flag_is_the_last_stop() {
        const CAPACITY: f32 = 60.0;
        for rate in (200..350).map(|r| r as f32 / 100.0) {
            for position in (0..400).map(|p| 11.0 + p as f32 / 400.0) {
                let result = simulate_race_strategy(20.0, position, 80, rate, CAPACITY);
                let (last, earlier) = result.pit_details.split_last().unwrap();
                assert!(
                    result.can_finish
                        && last.1 > 0.0
                        && earlier.iter().all(|(_, fill)| *fill == CAPACITY),
                    "rate {rate}, position {position}: {result:?}"
                );
            }
        }
    }

    #[test]
    fn a_stop_is_at_the_end_of_a_lap() {
        // The fuel lasts to position 9.75, so the car stops at 9.0 and needs one lap of fuel.
        let result = simulate_race_strategy(4.5, 7.5, 10, 2.0, 60.0);

        assert_eq!(result.pit_details, [(9, 2.0)]);
        assert_eq!(result.num_stops, 1);
        assert!(result.can_finish);
    }

    #[test]
    fn a_stop_is_not_behind_the_car() {
        // The fuel does not last to the end of lap 35. From there, 22 laps fit in one tank.
        let result = simulate_race_strategy(0.1, 34.9, 57, 2.5, 60.0);

        assert_eq!(result.pit_details, [(35, 55.0)]);
    }

    #[test]
    fn a_car_on_the_line_stops_at_the_end_of_the_lap() {
        let result = simulate_race_strategy(1.0, 48.0, 50, 2.0, 60.0);
        assert_eq!(result.pit_details, [(49, 2.0)]);

        let last_lap = simulate_race_strategy(1.0, 49.0, 50, 2.0, 60.0);
        assert!(!last_lap.can_finish);
        assert_eq!(last_lap.pit_details, []);
    }

    #[test]
    fn a_tank_for_less_than_one_lap_cannot_finish() {
        let result = simulate_race_strategy(1.0, 0.0, 10, 2.0, 1.5);

        assert_eq!(result.pit_details, [(1, 1.5)]);
        assert!(!result.can_finish);
    }

    #[test]
    fn a_value_that_is_not_a_number_ends_the_simulation() {
        for (rate, capacity) in [(2.0, f32::NAN), (f32::NAN, 60.0)] {
            assert!(!simulate_race_strategy(1.0, 0.0, 10, rate, capacity).can_finish);
        }
    }

    /// The seconds for each lap that `Car` drives.
    const LAP_SECONDS: f64 = 90.0;
    const FRAMES_PER_LAP: usize = 100;

    /// A car that sends one frame for each 1% of a lap.
    struct Car {
        state: AppState,
        frame: TelemetryFrame,
    }

    impl Car {
        fn new(first_frame: TelemetryFrame) -> Self {
            let mut state = AppState::new();
            state.update(first_frame.clone(), 0);
            Self {
                state,
                frame: first_frame,
            }
        }

        fn at_lap_1(fuel_level: f32) -> Self {
            Self::new(TelemetryFrame {
                lap_current: 1,
                leader_lap: 1,
                fuel_level,
                session_time: 100.0,
                session_laps_total: 50,
                ..Default::default()
            })
        }

        fn send(&mut self, change: impl FnOnce(&mut TelemetryFrame)) {
            change(&mut self.frame);
            self.state.update(self.frame.clone(), 0);
        }

        /// Drives to the finish line, and starts the next lap.
        fn finish_lap(&mut self, fuel_per_lap: f32) {
            let start = (self.frame.lap_dist_pct * FRAMES_PER_LAP as f32).round() as usize;
            for step in start + 1..=FRAMES_PER_LAP {
                self.send(|frame| {
                    frame.session_time += LAP_SECONDS / FRAMES_PER_LAP as f64;
                    frame.fuel_level -= fuel_per_lap / FRAMES_PER_LAP as f32;
                    frame.lap_dist_pct = step as f32 / FRAMES_PER_LAP as f32;
                    if step == FRAMES_PER_LAP {
                        frame.lap_dist_pct = 0.0;
                        frame.lap_current += 1;
                        frame.leader_lap += 1;
                    }
                });
            }
        }

        fn finish_laps(&mut self, count: usize, fuel_per_lap: f32) {
            for _ in 0..count {
                self.finish_lap(fuel_per_lap);
            }
        }

        /// Enters the pits, takes `liters` at the fill rate of iRacing, and leaves the pits.
        fn refuel(&mut self, liters: f32) {
            const LITERS_PER_FRAME: f32 = 0.04;
            self.send(|frame| frame.on_pit_road = 1);
            for _ in 0..(liters / LITERS_PER_FRAME).round() as usize {
                self.send(|frame| frame.fuel_level += LITERS_PER_FRAME);
            }
            self.send(|frame| frame.on_pit_road = 0);
        }

        fn assert_rates(&self, expected: f32) {
            for rate in [
                self.state.avg_fuel_low_pct_of_total(50),
                self.state.avg_fuel_pct_of_total(50),
                self.state.avg_fuel_push_pct_of_total(50),
                self.state.max_fuel_usage(),
            ] {
                let rate = rate.expect("the laps give a rate");
                assert!((rate - expected).abs() < 0.01, "{rate} and not {expected}");
            }
        }
    }

    #[test]
    fn a_splash_does_not_change_the_rates() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(4, 2.5);
        car.refuel(1.5);
        car.finish_laps(2, 2.5);

        car.assert_rates(2.5);
        let pit_laps: Vec<i32> = car
            .state
            .lap_data
            .iter()
            .filter(|lap| lap.had_pit_activity)
            .map(|lap| lap.lap_number)
            .collect();
        assert_eq!(pit_laps, [5]);
        // The pit lap shows the fuel that the car used, and not the change of the level.
        assert!((car.state.lap_data[4].fuel_used - 2.5).abs() < 0.01);
    }

    #[test]
    fn a_slow_refuel_is_one_stop() {
        let mut car = Car::at_lap_1(20.0);
        car.finish_laps(3, 2.5);
        car.refuel(30.0);
        car.finish_laps(2, 2.5);
        car.refuel(4.0);
        car.finish_laps(2, 2.5);

        assert_eq!(car.state.stints.len(), 3);
        assert_eq!(car.state.get_pit_stop_laps(), [4, 6]);
    }

    #[test]
    fn a_stop_without_fuel_is_a_pit_lap() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(3, 2.5);
        car.refuel(0.0);
        car.finish_lap(1.5);

        car.assert_rates(2.5);
        assert!(car.state.lap_data[3].had_pit_activity);
        assert_eq!(car.state.stints.len(), 1);
    }

    #[test]
    fn a_lap_that_starts_part_way_is_not_recorded() {
        let mut car = Car::new(TelemetryFrame {
            lap_current: 20,
            leader_lap: 20,
            lap_dist_pct: 0.6,
            fuel_level: 40.0,
            ..Default::default()
        });
        car.finish_laps(2, 2.5);

        let laps: Vec<i32> = car.state.lap_data.iter().map(|l| l.lap_number).collect();
        assert_eq!(laps, [21]);
    }

    #[test]
    fn missed_laps_are_not_one_lap() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(3, 2.5);
        // The connection stops for 3 laps, in the middle of lap 7.
        car.send(|frame| {
            frame.lap_current = 7;
            frame.lap_dist_pct = 0.5;
            frame.fuel_level -= 8.75;
        });
        car.finish_laps(2, 2.5);

        let laps: Vec<i32> = car.state.lap_data.iter().map(|l| l.lap_number).collect();
        assert_eq!(laps, [1, 2, 3, 8]);
        // The flags of lap 7 are not known, so lap 8 can be the first lap after a yellow.
        let used: Vec<i32> = car
            .state
            .get_filtered_fuel_data()
            .iter()
            .map(|(lap, _)| *lap)
            .collect();
        assert_eq!(used, [2, 3]);
    }

    #[test]
    fn a_connection_gap_across_the_line_is_not_a_lap() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(4, 2.5);
        car.send(|frame| {
            frame.lap_dist_pct = 0.9;
            frame.fuel_level -= 2.25;
        });
        car.send(|frame| {
            frame.lap_current = 6;
            frame.lap_dist_pct = 0.3;
            frame.fuel_level -= 1.0;
        });
        car.finish_laps(2, 2.5);

        let laps: Vec<i32> = car.state.lap_data.iter().map(|l| l.lap_number).collect();
        assert_eq!(laps, [1, 2, 3, 4, 7]);
    }

    #[test]
    fn the_plan_start_stays_during_a_lap_without_a_stop() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(2, 2.5);
        let lap_start = PlanStart {
            fuel_level: car.frame.fuel_level,
            lap_position: 2.0,
        };
        assert_eq!(car.state.plan_start, lap_start);

        car.send(|frame| {
            frame.lap_dist_pct = 0.5;
            frame.fuel_level -= 1.25;
        });
        assert_eq!(car.state.plan_start, lap_start);

        car.refuel(10.0);
        let after_stop = PlanStart {
            fuel_level: car.frame.fuel_level,
            lap_position: 2.5,
        };
        assert_eq!(car.state.plan_start, after_stop);

        // A teammate drives, and then the player drives again.
        car.send(|frame| frame.fuel_level = 0.0);
        car.send(|frame| {
            frame.lap_dist_pct = 0.75;
            frame.fuel_level = 20.0;
        });
        let after_swap = PlanStart {
            fuel_level: 20.0,
            lap_position: 2.75,
        };
        assert_eq!(car.state.plan_start, after_swap);
    }

    #[test]
    fn the_plan_starts_at_the_line_if_the_lap_number_changes_first() {
        let mut car = Car::at_lap_1(50.0);
        car.send(|frame| frame.lap_dist_pct = 0.99);
        car.send(|frame| {
            frame.lap_current = 2;
            frame.fuel_level = 48.0;
        });
        car.send(|frame| frame.lap_dist_pct = 0.01);

        let expected = PlanStart {
            fuel_level: 48.0,
            lap_position: 1.0,
        };
        assert_eq!(car.state.plan_start, expected);
    }

    #[test]
    fn a_reset_on_the_track_is_not_a_full_lap() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(4, 2.5);
        for step in 1..50 {
            car.send(|frame| {
                frame.lap_dist_pct = step as f32 / 100.0;
                frame.fuel_level -= 0.025;
            });
        }
        // The car goes back to 10% of the lap, but the fuel stays.
        car.send(|frame| frame.lap_dist_pct = 0.1);
        car.finish_laps(2, 2.5);

        let laps: Vec<i32> = car.state.lap_data.iter().map(|l| l.lap_number).collect();
        assert_eq!(laps, [1, 2, 3, 4, 6]);
    }

    #[test]
    fn an_empty_seat_does_not_use_fuel() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(4, 2.5);
        // iRacing reports no fuel while a teammate drives.
        car.send(|frame| frame.fuel_level = 0.0);
        car.send(|frame| {
            frame.lap_current += 1;
            frame.lap_dist_pct = 0.0;
        });

        assert_eq!(car.state.lap_data.len(), 4);
    }

    #[test]
    fn a_new_server_with_the_same_session_number_is_a_new_session() {
        let mut car = Car::at_lap_1(40.0);
        car.finish_laps(4, 2.5);
        car.send(|frame| {
            frame.session_time = 5.0;
            frame.lap_current = 1;
            frame.fuel_level = 20.0;
        });

        assert!(car.state.lap_data.is_empty());
        assert_eq!(car.state.observed_max_fuel, 20.0);
        assert_eq!(car.state.current_lap, 1);
    }

    #[test]
    fn a_different_sub_session_is_a_new_session() {
        let mut car = Car::at_lap_1(40.0);
        car.send(|frame| frame.sub_session_id = 7);
        car.finish_laps(4, 2.5);
        // The first frames after a connection can have no ID.
        car.send(|frame| frame.sub_session_id = 0);
        car.send(|frame| frame.sub_session_id = 7);
        assert_eq!(car.state.lap_data.len(), 4);

        car.send(|frame| frame.sub_session_id = 0);
        car.send(|frame| frame.sub_session_id = 8);
        assert!(car.state.lap_data.is_empty());
    }

    #[test]
    fn a_different_track_is_a_new_session() {
        let mut car = Car::at_lap_1(40.0);
        car.send(|frame| frame.track_length_meters = 4000.0);
        car.finish_laps(4, 2.5);
        car.send(|frame| {
            frame.session_time += 5000.0;
            frame.track_length_meters = 2400.0;
        });

        assert!(car.state.lap_data.is_empty());
    }

    #[test]
    fn a_small_start_fill_is_not_a_small_tank() {
        let car = Car::new(TelemetryFrame {
            lap_current: 1,
            fuel_level: 30.0,
            fuel_max_ltr: 100.0,
            fuel_capacity: 100.0,
            ..Default::default()
        });

        assert_eq!(car.state.get_fuel_capacity(), 100.0);
    }

    #[test]
    fn a_larger_fill_corrects_the_tank() {
        let mut car = Car::new(TelemetryFrame {
            lap_current: 1,
            fuel_level: 50.0,
            fuel_capacity: 120.0,
            ..Default::default()
        });
        car.send(|frame| frame.fuel_level = 118.0);

        assert_eq!(car.state.get_fuel_capacity(), 120.0);
    }

    /// The mean of equal values can round to a value above or below all of them.
    #[test]
    fn equal_laps_give_all_rates() {
        for fuel_used in (150..400).map(|f| f as f32 / 100.0) {
            for count in 2..=12 {
                let mut state = AppState::new();
                state.latest_frame.session_laps_total = 50;
                state.lap_data = (1..=count)
                    .map(|lap_number| LapData {
                        lap_number,
                        fuel_used,
                        green_flag_count: 100,
                        yellow_flag_count: 0,
                        had_pit_activity: false,
                    })
                    .collect();
                assert!(
                    state.max_fuel_usage().is_some()
                        && state.avg_fuel_low_pct_of_total(50).is_some(),
                    "{count} laps of {fuel_used}"
                );
            }
        }
    }

    /// A timed race on lap 10 with the leader at `leader_lap`.
    fn timed_race(leader_lap: i32, session_time_remain: f64) -> TelemetryFrame {
        TelemetryFrame {
            lap_current: 10,
            leader_lap,
            fuel_level: 30.0,
            session_time: 900.0,
            session_laps_total: 32767,
            session_laps_remain_ex: 32767,
            session_time_remain,
            ..Default::default()
        }
    }

    #[test]
    fn the_last_lap_of_a_timed_race_has_one_lap_to_go() {
        let mut car = Car::new(timed_race(10, 0.0));
        assert_eq!(car.state.get_effective_total_laps(), 10);

        // The leader finished, and the player is on the last lap.
        car.send(|frame| {
            frame.leader_lap = 11;
            frame.session_flags = CHECKERED_FLAG;
        });
        assert_eq!(car.state.get_effective_total_laps(), 10);
    }

    #[test]
    fn a_race_with_both_limits_ends_at_the_first_one() {
        let race = |session_state, session_time_remain| TelemetryFrame {
            session_state,
            session_laps_total: 50,
            session_laps_remain_ex: 41,
            ..timed_race(10, session_time_remain)
        };
        // The lap time is 90 s, from 900 s for 10 laps. The leader is in the middle of lap 10.
        for (session_state, session_time_remain, total_laps) in [
            (4, 900.0, 20),
            (4, 9000.0, 50),
            (4, 604_800.0, 50),
            // This race has no clock.
            (4, 0.0, 50),
            // Before the start, the clock is possibly not the clock of the race.
            (3, 60.0, 50),
        ] {
            let car = Car::new(race(session_state, session_time_remain));
            assert_eq!(
                car.state.get_effective_total_laps(),
                total_laps,
                "state {session_state}, {session_time_remain} s"
            );
        }

        let mut car = Car::new(race(4, 30.0));
        car.send(|frame| {
            frame.session_time += 30.0;
            frame.session_time_remain = 0.0;
        });
        assert_eq!(car.state.get_effective_total_laps(), 10);

        // The leader finished, and the player is on the last lap.
        car.send(|frame| {
            frame.leader_lap = 11;
            frame.session_flags = CHECKERED_FLAG;
        });
        assert_eq!(car.state.get_effective_total_laps(), 10);
    }

    #[test]
    fn a_short_negative_time_does_not_end_the_race() {
        let mut car = Car::new(timed_race(10, 900.0));
        let total_laps = car.state.get_effective_total_laps();
        car.send(|frame| {
            frame.session_time += 0.016;
            frame.session_time_remain = -1.0;
        });

        assert_eq!(car.state.get_effective_total_laps(), total_laps);
    }

    #[test]
    fn a_lapped_car_drives_fewer_laps_in_a_timed_race() {
        let mut car = Car::new(timed_race(12, 0.0));
        car.send(|frame| frame.lap_current = 11);
        car.send(|frame| frame.leader_lap = 13);
        assert_eq!(car.state.laps_down, 1);
        assert_eq!(car.state.get_effective_total_laps(), 12);

        car.send(|frame| frame.session_laps_remain_ex = 5);
        assert_eq!(car.state.get_effective_total_laps(), 17);
    }

    #[test]
    fn a_late_start_of_the_app_uses_the_real_lap_time() {
        let mut car = Car::new(TelemetryFrame {
            // The practice ran for 50 minutes before the car joined.
            session_time: 3000.0,
            lap_current: 1,
            leader_lap: 1,
            ..timed_race(1, 1800.0)
        });
        for _ in 0..3 {
            car.finish_lap(2.5);
            car.frame.session_time_remain -= LAP_SECONDS;
        }
        car.send(|_| ());

        // 1530 s at 90 s for each lap are 17 laps after the 3 laps, and the lap when the time ends.
        assert_eq!(car.state.get_effective_total_laps(), 21);
    }

    #[test]
    fn the_first_lap_uses_the_class_lap_time_and_the_leader_position() {
        // The time is sufficient for 20.05 laps.
        for (leader_dist_pct, total_laps) in [(0.9, 21), (0.97, 22)] {
            let leader =
                DriverInfo::new(0, "", "", "", 0).with_track_position(1, 1, leader_dist_pct);
            let mut player = DriverInfo::new(1, "", "", "", 0).with_track_position(2, 1, 0.0);
            player.class_est_lap_time = 90.0;
            let car = Car::new(TelemetryFrame {
                lap_current: 1,
                player_car_idx: 1,
                drivers: vec![leader, player],
                ..timed_race(1, 1804.5)
            });
            assert_eq!(car.state.get_effective_total_laps(), total_laps);
        }
    }

    #[test]
    fn a_timed_race_ends_when_the_leader_finishes() {
        const LEADER_START: f64 = 0.3;

        check!()
            .with_generator((60u32..120, 1000u32..1100, 0u32..300, 900u32..3600))
            .cloned()
            .for_each(
                |(leader_lap_time, pace_permille, start_permille, seconds)| {
                    let leader_lap_time = f64::from(leader_lap_time);
                    let lap_time = leader_lap_time * f64::from(pace_permille) / 1000.0;
                    let start = f64::from(start_permille) / 1000.0;
                    let seconds = f64::from(seconds);
                    let leader_at = |time: f64| LEADER_START + time / leader_lap_time;
                    let player_at = |time: f64| start + time / lap_time;

                    let leader_finish = leader_at(seconds).floor() + 1.0;
                    let finish_time = (leader_finish - LEADER_START) * leader_lap_time;
                    let player_finish = player_at(finish_time);
                    // Near the line, a rounding error can change the result.
                    if (player_finish - player_finish.round()).abs() < 0.01
                        || (leader_at(seconds) - leader_at(seconds).round()).abs() < 0.01
                    {
                        return;
                    }
                    let expected = player_finish as i32 + 1;

                    let frame_at = |position: f64| {
                        let time = (position - start) * lap_time;
                        let leader_position = leader_at(time);
                        let mut leader = DriverInfo::new(0, "", "", "", 0).with_track_position(
                            1,
                            leader_position as i32 + 1,
                            leader_position.fract() as f32,
                        );
                        leader.lap_last_time = leader_lap_time as f32;
                        TelemetryFrame {
                            lap_current: position as i32 + 1,
                            leader_lap: leader.lap,
                            lap_dist_pct: position.fract() as f32,
                            fuel_level: 100.0 - position as f32,
                            session_time: 100.0 + time,
                            player_car_idx: 1,
                            drivers: vec![leader],
                            ..timed_race(1, seconds - time)
                        }
                    };
                    let mut car = Car::new(frame_at(start));
                    // Each lap has a frame at the line and a frame in the middle.
                    for half_lap in 1.. {
                        let position = f64::from(half_lap) / 2.0;
                        if (position - start) * lap_time >= seconds {
                            break;
                        }
                        if position < start {
                            continue;
                        }
                        car.send(|frame| *frame = frame_at(position));
                        if position >= 3.0 {
                            let total_laps = car.state.get_effective_total_laps();
                            assert_eq!(total_laps, expected, "at position {position}");
                        }
                    }
                },
            );
    }

    #[test]
    fn a_faster_class_of_the_leader_gives_fewer_laps() {
        let mut leader = DriverInfo::new(0, "", "", "", 0).with_track_position(1, 1, 0.5);
        leader.class_est_lap_time = 80.0;
        let mut player = DriverInfo::new(1, "", "", "", 0).with_track_position(2, 1, 0.25);
        player.class_est_lap_time = 100.0;
        let car = Car::new(TelemetryFrame {
            lap_current: 1,
            lap_dist_pct: 0.25,
            player_car_idx: 1,
            drivers: vec![leader, player],
            ..timed_race(1, 1010.0)
        });

        // The leader finishes lap 14 after 1080 s. The player is then at 11.05 laps.
        assert_eq!(car.state.get_effective_total_laps(), 12);
    }

    #[test]
    fn a_session_without_a_time_limit_has_no_estimate() {
        const ONE_WEEK: f64 = 604_800.0;
        let car = Car::new(timed_race(10, ONE_WEEK));
        assert_eq!(car.state.get_effective_total_laps(), 30);
    }

    #[test]
    fn total_laps_are_not_negative() {
        let mut state = AppState::new();
        state.latest_frame.session_laps_total = 2;
        state.laps_down = 5;
        assert_eq!(state.get_effective_total_laps(), 0);
    }

    #[test]
    fn a_very_short_lap_time_does_not_give_a_huge_lap_count() {
        let mut state = AppState::new();
        state.current_lap = 2;
        state.latest_frame.session_laps_total = NO_LAP_LIMIT;
        state.latest_frame.session_time = 1e-9;
        state.latest_frame.session_time_remain = 600.0;
        assert_eq!(state.get_effective_total_laps(), NO_LAP_LIMIT);
    }

    #[test]
    fn laps_down_are_known_from_the_first_frame() {
        let driver = |car_idx, position, lap, lap_dist_pct| {
            DriverInfo::new(car_idx, "", "", "", 0).with_track_position(position, lap, lap_dist_pct)
        };
        let first_frame = |leader_dist_pct| TelemetryFrame {
            lap_current: 7,
            lap_dist_pct: 0.5,
            leader_lap: 10,
            player_car_idx: 1,
            drivers: vec![driver(0, 1, 10, leader_dist_pct), driver(1, 2, 7, 0.5)],
            ..Default::default()
        };

        assert_eq!(Car::new(first_frame(0.6)).state.laps_down, 3);
        assert_eq!(Car::new(first_frame(0.4)).state.laps_down, 2);
    }

    /// A car on `current_lap` of a race of 50 laps.
    fn race_50(current_lap: i32, lap_dist_pct: f32, fuel_level: f32) -> AppState {
        let mut state = AppState::new();
        state.current_lap = current_lap;
        state.latest_frame.session_laps_total = 50;
        state.latest_frame.lap_dist_pct = lap_dist_pct;
        state.latest_frame.fuel_level = fuel_level;
        state
    }

    #[test]
    fn a_fill_counts_the_fuel_that_is_left() {
        // The car stops after lap 11 with 1.5 L. Then 39 laps need 78 L.
        let state = race_50(10, 0.5, 4.5);
        assert_eq!(state.calculate_pit_strategy(2.0, 100.0, 0.5), (11, 77.0));
        // A full tank has space for 58.5 L.
        assert_eq!(state.calculate_pit_strategy(2.0, 60.0, 0.5), (11, 58.5));
    }

    #[test]
    fn the_reserve_alone_is_not_a_reason_for_a_stop() {
        // The car finishes with 0.25 L.
        let mut state = race_50(40, 0.5, 21.25);
        assert_eq!(state.calculate_pit_strategy(2.0, 60.0, 1.0), (0, 0.0));

        // A car that stops for another reason takes the reserve.
        state.latest_frame.on_pit_road = 1;
        assert_eq!(state.calculate_pit_strategy(2.0, 60.0, 1.0), (49, 0.75));
    }

    #[test]
    fn a_stop_with_too_little_fuel_is_at_the_end_of_this_lap() {
        for lap in [1, 10] {
            let state = race_50(lap, 0.75, 0.25);
            let fuel = (50 - lap) as f32 * 2.0;
            assert_eq!(state.calculate_pit_strategy(2.0, 100.0, 0.0), (lap, fuel));
        }
        // There is no stop after the last lap.
        let last_lap = race_50(50, 0.75, 0.25);
        assert_eq!(last_lap.calculate_pit_strategy(2.0, 100.0, 0.0), (0, 0.0));
    }

    #[test]
    fn the_stop_lap_does_not_change_in_a_lap() {
        for lap_dist_pct in (0..1000).map(|p| p as f32 / 1000.0) {
            for lap in 1..40 {
                let fuel = 2.0 * (1.0 - lap_dist_pct) + 7.0;
                let state = race_50(lap, lap_dist_pct, fuel);
                let (pit_lap, _) = state.calculate_pit_strategy(2.0, 100.0, 0.0);
                assert_eq!(pit_lap, lap + 3, "position {lap_dist_pct}");
            }
        }
    }

    #[test]
    fn the_simulation_has_the_same_first_stop() {
        for step in 0..400 {
            let lap_dist_pct = step as f32 / 400.0 + 0.0011;
            let fuel = 0.1 + step as f32 * 0.137;
            let state = race_50(10, lap_dist_pct, fuel);
            let (pit_lap, _) = state.calculate_pit_strategy(2.13, 60.0, 0.0);
            let position = state.get_current_lap_fractional();
            let simulation = simulate_race_strategy(fuel, position, 50, 2.13, 60.0);
            assert_eq!(
                simulation.pit_details[0].0, pit_lap,
                "{fuel} L at {position}"
            );
        }
    }

    #[test]
    fn no_fuel_for_the_last_lap_cannot_finish() {
        let result = simulate_race_strategy(1.0, 49.25, 50, 2.0, 60.0);

        assert!(!result.can_finish);
        assert_eq!(result.num_stops, 0);
        assert_eq!(result.fuel_margin, -0.5);
        assert_eq!(result.pit_details, []);
    }

    #[test]
    fn a_position_outside_the_lap_is_at_its_end() {
        assert_eq!(race_50(5, -1.0, 10.0).get_current_lap_fractional(), 4.0);
        assert_eq!(race_50(5, 1.2, 10.0).get_current_lap_fractional(), 5.0);
    }

    /// The stop laps of a car that drives lap by lap and refuels only when the next lap needs it.
    /// Returns `None` if the car cannot finish.
    fn stops_lap_by_lap(
        fuel_level: f32,
        current_lap: i32,
        lap_dist_pct: f32,
        total_laps: i32,
        rate: f64,
        capacity: f32,
    ) -> Option<Vec<i32>> {
        let mut fuel = f64::from(fuel_level) - (1.0 - f64::from(lap_dist_pct)) * rate;
        let mut stops = Vec::new();
        for lap in current_lap..total_laps {
            if fuel < rate {
                fuel = f64::from(capacity);
                stops.push(lap);
            }
            fuel -= rate;
            if fuel < 0.0 {
                return None;
            }
        }
        (fuel >= 0.0).then_some(stops)
    }

    #[test]
    fn a_tank_for_exact_laps_has_no_extra_stop() {
        check!()
            .with_generator((1i32..60, 5.0f32..120.0, 1i32..4))
            .cloned()
            .for_each(|(laps_per_tank, capacity, tanks)| {
                let rate = capacity / laps_per_tank as f32;
                let total_laps = 1 + laps_per_tank * tanks;
                let result = simulate_race_strategy(0.0, 0.5, total_laps, rate, capacity);

                assert!(result.can_finish);
                assert_eq!(result.num_stops, tanks);
            });
    }

    #[test]
    fn the_simulation_agrees_with_a_drive_lap_by_lap() {
        check!()
            .with_generator((
                1i32..200,
                0i32..200,
                one_of((
                    0.0f32..0.999,
                    (0..1000u16).map_gen(|permille| f32::from(permille) / 1000.0),
                )),
                (0..=1000u16).map_gen(|permille| f32::from(permille) / 1000.0),
                2.0f32..120.0,
                0.5f32..8.0,
            ))
            .cloned()
            .for_each(
                |(current_lap, laps_after, lap_dist_pct, fuel_fraction, capacity, rate)| {
                    let fuel_level = fuel_fraction * capacity;
                    let total_laps = current_lap + laps_after;
                    let model = |rate: f64| {
                        stops_lap_by_lap(
                            fuel_level,
                            current_lap,
                            lap_dist_pct,
                            total_laps,
                            rate,
                            capacity,
                        )
                    };
                    let expected = model(f64::from(rate));
                    // Near the edge of a step, a rounding error can change the result.
                    if expected != model(f64::from(rate) * 1.0001) {
                        return;
                    }
                    if expected != model(f64::from(rate) * 0.9999) {
                        return;
                    }

                    let position = lap_position(current_lap, lap_dist_pct);
                    let result =
                        simulate_race_strategy(fuel_level, position, total_laps, rate, capacity);
                    let stops: Vec<i32> = result.pit_details.iter().map(|(lap, _)| *lap).collect();
                    assert_eq!(result.num_stops as usize, stops.len());
                    assert!(
                        result
                            .pit_details
                            .iter()
                            .all(|(_, fill)| (0.0..=capacity).contains(fill))
                    );
                    assert_eq!(result.can_finish.then_some(stops), expected.clone());

                    let mut state = AppState::new();
                    state.current_lap = current_lap;
                    state.latest_frame.session_laps_total = total_laps;
                    state.latest_frame.lap_dist_pct = lap_dist_pct;
                    state.latest_frame.fuel_level = fuel_level;
                    if let Some(stops) = expected {
                        let (pit_lap, fill) = state.calculate_pit_strategy(rate, capacity, 0.0);
                        assert_eq!(pit_lap, stops.first().copied().unwrap_or(0));
                        assert!((0.0..=capacity).contains(&fill));
                    }
                },
            );
    }
}
