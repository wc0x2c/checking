//! Makes a telemetry frame from a row of the iRacing shared memory.

use crate::irsdk::Row;
use crate::session_info::SessionDriver;
use crate::{fuel_capacity, session_info, session_max_fuel_ltr};
use checking_protocol::{
    DriverInfo, MAX_DRIVERS, PROTOCOL_VERSION, TelemetryFrame, current_time_ms,
};
use std::collections::HashMap;

// `irsdk_TrkLoc`
const IN_PIT_STALL: i32 = 1;
const APPROACHING_PITS: i32 = 2;
const ON_TRACK: i32 = 3;

/// The values of the session info. They change only when the session info changes.
#[derive(Debug, Default, PartialEq)]
pub struct SessionValues {
    /// The session limit in liters, or 0.0 if it is not known.
    max_fuel_ltr: f32,
    /// 0.0 if it is not known.
    track_length_m: f32,
    /// 0 if it is not known.
    sub_session_id: i32,
    drivers: Vec<SessionDriver>,
}

impl SessionValues {
    /// Reads the values that the session info has, and keeps the others. Returns an error if the
    /// drivers are not readable.
    pub fn update(&mut self, text: &str) -> anyhow::Result<()> {
        if let Some(max_fuel) = session_max_fuel_ltr(text) {
            self.max_fuel_ltr = max_fuel;
        }
        if let Some(track_length) = session_info::track_length_m(text) {
            self.track_length_m = track_length;
        }
        if let Some(sub_session_id) = session_info::sub_session_id(text) {
            self.sub_session_id = sub_session_id;
        }
        self.drivers = SessionDriver::list(text)?;
        Ok(())
    }
}

/// Counts the laps of each car since its last pit stop.
#[derive(Debug, Default)]
pub struct PitTracker {
    /// The `sub_session_id` and the session number.
    session: (i32, i32),
    /// The lap of the last pit stop for each car index. For a car that did not stop, it is the lap
    /// when the tracker first saw the car.
    last_pit_laps: HashMap<i32, i32>,
}

impl PitTracker {
    /// Forgets the pit stops when the session changes, because the lap count starts again.
    fn start_session(&mut self, session: (i32, i32)) {
        if self.session != session {
            self.session = session;
            self.last_pit_laps.clear();
        }
    }

    fn laps_since_pit(&mut self, car_idx: i32, lap: i32, is_in_pit: bool) -> i32 {
        let last_pit_lap = self.last_pit_laps.entry(car_idx).or_insert(lap);
        if is_in_pit {
            *last_pit_lap = lap;
        }
        lap.saturating_sub(*last_pit_lap).max(0)
    }
}

/// Makes a frame. A value that the car or the session does not have is 0.
pub fn telemetry_frame(
    row: &Row,
    session: &SessionValues,
    pit_tracker: &mut PitTracker,
) -> TelemetryFrame {
    let session_num = row.i32("SessionNum").unwrap_or_default();
    pit_tracker.start_session((session.sub_session_id, session_num));
    let drivers = drivers(row, session, pit_tracker);
    TelemetryFrame {
        version: PROTOCOL_VERSION,
        timestamp_ms: current_time_ms(),

        // Driving inputs
        speed: row.f32("Speed").unwrap_or_default(),
        rpm: row.f32("RPM").unwrap_or_default(),
        gear: row.i32("Gear").unwrap_or_default(),
        throttle: row.f32("Throttle").unwrap_or_default(),
        brake: row.f32("Brake").unwrap_or_default(),
        clutch: row.f32("Clutch").unwrap_or_default(),
        steering_wheel_angle: row.f32("SteeringWheelAngle").unwrap_or_default(),

        // Timing
        session_time: row.f64("SessionTime").unwrap_or_default(),
        lap_current: row.i32("Lap").unwrap_or_default(),
        lap_best_time: row.f32("LapBestLapTime").unwrap_or_default(),
        lap_last_time: row.f32("LapLastLapTime").unwrap_or_default(),
        lap_dist_pct: row.f32("LapDistPct").unwrap_or_default(),
        leader_lap: leader_lap(row),

        // Car state
        fuel_level: row.f32("FuelLevel").unwrap_or_default(),
        fuel_level_pct: row.f32("FuelLevelPct").unwrap_or_default(),
        fuel_max_ltr: session.max_fuel_ltr,
        fuel_use_per_hour: row.f32("FuelUsePerHour").unwrap_or_default(),
        pit_sv_fuel: row.f32("PitSvFuel").unwrap_or_default(),
        fuel_capacity: fuel_capacity(
            session.max_fuel_ltr,
            row.f32("FuelLevel").unwrap_or_default(),
            row.f32("FuelLevelPct").unwrap_or_default(),
        ),
        oil_temp: row.f32("OilTemp").unwrap_or_default(),
        water_temp: row.f32("WaterTemp").unwrap_or_default(),
        oil_pressure: row.f32("OilPress").unwrap_or_default(),
        voltage: row.f32("Voltage").unwrap_or_default(),

        // Tires
        tire_temps_surface: tires(row, "tempCM"),
        tire_temps_inner: tires_by_side(row, "tempCR", "tempCL"),
        tire_temps_middle: tires(row, "tempCM"),
        tire_temps_outer: tires_by_side(row, "tempCL", "tempCR"),
        tire_pressure: tires(row, "pressure"),
        tire_wear: tires(row, "wearM"),

        // Position & session
        track_temp: row.f32("TrackTemp").unwrap_or_default(),
        air_temp: row.f32("AirTemp").unwrap_or_default(),
        track_length_meters: session.track_length_m,
        position: row.i32("PlayerCarPosition").unwrap_or_default(),
        class_position: row.i32("PlayerCarClassPosition").unwrap_or_default(),
        session_state: row.i32("SessionState").unwrap_or_default(),
        session_flags: row.i32("SessionFlags").unwrap_or_default() as u32,
        session_laps_total: row.i32("SessionLapsTotal").unwrap_or_default(),
        session_laps_remain_ex: row.i32("SessionLapsRemainEx").unwrap_or_default(),
        session_time_remain: row.f64("SessionTimeRemain").unwrap_or_default(),
        session_num,
        sub_session_id: session.sub_session_id,
        on_pit_road: row.i32("OnPitRoad").unwrap_or_default(),

        // Damage
        lr_shockdefl: row.f32("LRshockDefl").unwrap_or_default(),
        rr_shockdefl: row.f32("RRshockDefl").unwrap_or_default(),

        // Player car index
        player_car_idx: row.i32("PlayerCarIdx").unwrap_or_default(),

        // Car left/right detection (irsdk_CarLeftRight bitfield)
        car_left_right: row.i32("CarLeftRight").unwrap_or_default(),

        driver_count: drivers.len(),
        drivers,
    }
}

/// Returns the lap of the car in first position, or the lap of the player if no car has a position.
fn leader_lap(row: &Row) -> i32 {
    let leader_idx = row
        .i32_array("CarIdxPosition")
        .and_then(|positions| positions.iter().position(|&position| position == 1));
    leader_idx
        .and_then(|index| row.i32_array("CarIdxLap")?.get(index).copied())
        .or_else(|| row.i32("Lap"))
        .unwrap_or_default()
}

/// Reads the variable of each tire, for example `LFpressure`, in the order LF, RF, LR, RR.
fn tires(row: &Row, name: &str) -> Vec<f32> {
    tires_by_side(row, name, name)
}

/// The same as [`tires`], with a different variable for the left and the right tires. iRacing names
/// the edges of a tire left and right, so the inner edge is `CR` on a left tire and `CL` on a right
/// tire.
fn tires_by_side(row: &Row, left: &str, right: &str) -> Vec<f32> {
    [("LF", left), ("RF", right), ("LR", left), ("RR", right)]
        .iter()
        .map(|(tire, name)| row.f32(&format!("{tire}{name}")).unwrap_or_default())
        .collect()
}

/// Returns the drivers whose car is in the world.
fn drivers(row: &Row, session: &SessionValues, pit_tracker: &mut PitTracker) -> Vec<DriverInfo> {
    let ints = |name| row.i32_array(name).unwrap_or_default();
    let floats = |name| row.f32_array(name).unwrap_or_default();
    let positions = ints("CarIdxPosition");
    let class_positions = ints("CarIdxClassPosition");
    let laps = ints("CarIdxLap");
    let on_pit_road = ints("CarIdxOnPitRoad");
    let track_locations = ints("CarIdxTrackSurface");
    let lap_fractions = floats("CarIdxLapDistPct");
    let best_lap_times = floats("CarIdxBestLapTime");
    let last_lap_times = floats("CarIdxLastLapTime");
    let estimated_times = floats("CarIdxEstTime");

    session
        .drivers
        .iter()
        .filter_map(|driver| {
            let index = usize::try_from(driver.car_idx).ok()?;
            let int = |values: &[i32]| values.get(index).copied().unwrap_or_default();
            let float = |values: &[f32]| values.get(index).copied().unwrap_or_default();
            // iRacing gives -1 for a car that is not in the world.
            let lap_fraction = lap_fractions
                .get(index)
                .copied()
                .filter(|fraction| *fraction >= 0.0)?;
            let lap = int(&laps);
            let track_location = track_locations.get(index).copied().unwrap_or(ON_TRACK);
            let is_in_pit = matches!(track_location, IN_PIT_STALL | APPROACHING_PITS);
            Some(DriverInfo {
                car_class_id: driver.car_class_id,
                class_position: int(&class_positions),
                lap_best_time: float(&best_lap_times),
                lap_last_time: float(&last_lap_times),
                est_time: float(&estimated_times),
                class_est_lap_time: driver.car_class_est_lap_time,
                on_pit_road: i32::from(is_in_pit || int(&on_pit_road) != 0),
                track_surface: track_location,
                laps_since_pit: pit_tracker.laps_since_pit(driver.car_idx, lap, is_in_pit),
                is_pace_car: driver.is_pace_car,
                ..DriverInfo::new(
                    driver.car_idx,
                    &driver.user_name,
                    &driver.car_number,
                    &driver.lic_string,
                    driver.irating,
                )
                .with_track_position(int(&positions), lap, lap_fraction)
            })
        })
        .take(MAX_DRIVERS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::irsdk::IrSdkClient;
    use crate::irsdk::testing::{FakeMemory, Value};

    const SESSION_INFO: &str = "---\nWeekendInfo:\n SubSessionID: 12345678\n TrackLength: 2.0 km\n\nDriverInfo:\n \
        DriverCarFuelMaxLtr: 70.0\n DriverCarMaxFuelPct: 0.5\n Drivers:\n \
        - CarIdx: 0\n   UserName: \"Ann Lee\"\n   CarNumber: \"7\"\n   CarClassID: 117\n   IRating: 3500\n   \
        LicString: A 4.50\n   CarClassEstLapTime: 25.5\n \
        - CarIdx: 1\n   UserName: \"Not in the world\"\n \
        - CarIdx: 2\n   UserName: \"Pace Car\"\n   CarIsPaceCar: 1\n\n...\n";

    fn session() -> SessionValues {
        let mut session = SessionValues::default();
        session.update(SESSION_INFO).unwrap();
        session
    }

    #[test]
    fn the_frame_has_the_row_and_the_session_values() {
        let memory = FakeMemory::new(
            b"",
            &[
                ("Lap", Value::Ints(vec![9])),
                ("LapBestLapTime", Value::Floats(vec![24.5])),
                ("OnPitRoad", Value::Bools(vec![false])),
                ("SessionFlags", Value::Bits(0x8000_0004)),
                ("FuelLevel", Value::Floats(vec![17.5])),
                ("FuelLevelPct", Value::Floats(vec![0.5])),
                ("LFtempCL", Value::Floats(vec![71.0])),
                ("LFtempCM", Value::Floats(vec![72.0])),
                ("LFtempCR", Value::Floats(vec![73.0])),
                ("RFtempCL", Value::Floats(vec![81.0])),
                ("RFtempCM", Value::Floats(vec![82.0])),
                ("RFtempCR", Value::Floats(vec![83.0])),
                ("LFpressure", Value::Floats(vec![180.0])),
                ("RRpressure", Value::Floats(vec![190.0])),
                ("CarIdxPosition", Value::Ints(vec![2, 0, 1])),
                ("CarIdxClassPosition", Value::Ints(vec![1, 0, 0])),
                ("CarIdxLap", Value::Ints(vec![9, 0, 10])),
                ("CarIdxLapDistPct", Value::Floats(vec![0.25, -1.0, 0.5])),
                ("CarIdxOnPitRoad", Value::Bools(vec![false, false, true])),
                ("CarIdxTrackSurface", Value::Ints(vec![3, -1, 3])),
                ("CarIdxBestLapTime", Value::Floats(vec![24.5, 0.0, 0.0])),
                ("CarIdxLastLapTime", Value::Floats(vec![24.75, 0.0, 0.0])),
                ("CarIdxEstTime", Value::Floats(vec![6.25, 0.0, 12.0])),
            ],
        );
        let mut client = IrSdkClient::new(&memory);
        let row = client.read_new_row().unwrap().unwrap();
        let frame = telemetry_frame(&row, &session(), &mut PitTracker::default());

        let player = DriverInfo {
            car_class_id: 117,
            class_position: 1,
            lap_best_time: 24.5,
            lap_last_time: 24.75,
            est_time: 6.25,
            class_est_lap_time: 25.5,
            ..DriverInfo::new(0, "Ann Lee", "7", "A 4.50", 3500).with_track_position(2, 9, 0.25)
        };
        let pace_car = DriverInfo {
            class_position: 0,
            est_time: 12.0,
            on_pit_road: 1,
            is_pace_car: 1,
            ..DriverInfo::new(2, "Pace Car", "", "", 0).with_track_position(1, 10, 0.5)
        };
        assert_eq!(
            frame,
            TelemetryFrame {
                timestamp_ms: frame.timestamp_ms,
                lap_current: 9,
                lap_best_time: 24.5,
                leader_lap: 10,
                session_flags: 0x8000_0004,
                fuel_level: 17.5,
                fuel_level_pct: 0.5,
                fuel_max_ltr: 35.0,
                fuel_capacity: 35.0,
                track_length_meters: 2000.0,
                sub_session_id: 12_345_678,
                tire_temps_surface: vec![72.0, 82.0, 0.0, 0.0],
                tire_temps_inner: vec![73.0, 81.0, 0.0, 0.0],
                tire_temps_middle: vec![72.0, 82.0, 0.0, 0.0],
                tire_temps_outer: vec![71.0, 83.0, 0.0, 0.0],
                tire_pressure: vec![180.0, 0.0, 0.0, 190.0],
                driver_count: 2,
                drivers: vec![player, pace_car],
                ..TelemetryFrame::default()
            }
        );
    }

    #[test]
    fn a_bad_session_info_keeps_the_known_values() {
        let mut session = session();
        assert!(session.update("not the session info").is_err());
        assert_eq!(session, self::session());
    }

    #[test]
    fn laps_since_pit_start_again_at_a_stop_and_in_a_new_session() {
        let mut tracker = PitTracker::default();
        assert_eq!(tracker.laps_since_pit(1, 5, false), 0);
        assert_eq!(tracker.laps_since_pit(1, 20, false), 15);
        assert_eq!(tracker.laps_since_pit(1, 20, true), 0);
        assert_eq!(tracker.laps_since_pit(1, 22, false), 2);

        assert_eq!(tracker.laps_since_pit(2, i32::MIN, false), 0);
        assert_eq!(tracker.laps_since_pit(2, 5, false), i32::MAX);

        for session in [(0, 1), (7, 1)] {
            tracker.start_session(session);
            assert_eq!(tracker.laps_since_pit(1, 0, false), 0);
            assert_eq!(tracker.laps_since_pit(1, 3, false), 3);
        }
    }
}
