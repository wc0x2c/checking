//! Finds where the car is lowest to the ground in a recording.

use crate::ibt::{Corners, Recording, Sample};
use std::ops::Range;

/// A ride height at or below this value counts as a dip. iRacing measures the height to a reference
/// point on the chassis, so a dip does not prove that the car touched the ground.
pub const DIP_HEIGHT_MM: f32 = 0.0;

/// A lap is at speed when its mean speed is at least this part of the mean speed of the
/// fastest full lap in the recording. In a Kansas and a Pocono race, the slowest green lap
/// was at 0.89 and the fastest caution lap was at 0.68.
const MIN_SPEED_RATIO: f32 = 0.85;

/// A full lap starts and ends this near to the start/finish line, as a part of the lap.
const LINE_TOLERANCE: f32 = 0.01;

/// `lap` can change this many samples after `lap_fraction` goes back to 0, or before.
const MAX_LINE_LAG_SAMPLES: usize = 2;

/// A larger change of `lap_fraction` between two samples is a tow, a reset or lost data.
/// At 60 Hz, a car moves less than 0.003 of a lap between two samples on a short oval.
const MAX_FRACTION_STEP: f32 = 0.01;

#[derive(Debug, Clone, PartialEq)]
pub struct LapRideHeight {
    pub lap: i32,
    /// The samples of this lap in `Recording::samples`.
    pub samples: Range<usize>,
    pub lap_time_s: f64,
    /// Consecutive samples at or below `DIP_HEIGHT_MM` are one dip.
    pub dips: Corners<usize>,
    /// The minimum of the lap. It is NaN only when all heights of the corner are NaN.
    pub lowest_mm: Corners<f32>,
}

impl LapRideHeight {
    /// Lists the full laps at speed, in the order that the car drove them.
    ///
    /// The list includes the first lap after a rolling start when its mean speed is high
    /// enough. It does not include a lap that the car did not complete. A recording that
    /// has only slow laps lists those laps, because there is no faster lap to compare.
    pub fn all(recording: &Recording) -> Vec<Self> {
        let samples = recording.samples.as_slice();
        let mut next_start = 0;
        // The session time goes back when a new session starts. The lap number can stay
        // the same there, so the lap number alone does not separate the two laps.
        let full_laps: Vec<Range<usize>> = samples
            .chunk_by(|a, b| a.lap == b.lap && a.session_time_s <= b.session_time_s)
            .map(|lap| {
                let start = next_start;
                next_start += lap.len();
                start..next_start
            })
            .filter(|lap| is_full_lap(&samples[lap.clone()]))
            .collect();

        let fastest_mps = full_laps
            .iter()
            .map(|lap| mean_speed_mps(&samples[lap.clone()]))
            .fold(0.0, f32::max);
        full_laps
            .into_iter()
            .filter(|lap| mean_speed_mps(&samples[lap.clone()]) >= fastest_mps * MIN_SPEED_RATIO)
            .map(|lap| Self::new(samples, lap))
            .collect()
    }

    /// Measures one lap. `lap` must not be empty.
    fn new(samples: &[Sample], lap: Range<usize>) -> Self {
        let first = &samples[lap.start];
        let last = &samples[lap.end - 1];
        let end_time_s = samples
            .get(lap.end)
            .map(|next| next.session_time_s)
            .filter(|next_time_s| *next_time_s >= last.session_time_s)
            .unwrap_or(last.session_time_s);

        let is_dip = |sample: &Sample, height_of: fn(&Corners<f32>) -> f32| {
            height_of(&sample.ride_height_mm) <= DIP_HEIGHT_MM
        };
        let dips = |height_of: fn(&Corners<f32>) -> f32| {
            lap.clone()
                .filter(|&index| {
                    let was_dip = index > 0 && is_dip(&samples[index - 1], height_of);
                    is_dip(&samples[index], height_of) && !was_dip
                })
                .count()
        };
        // `f32::min` ignores a NaN argument, so the first number replaces the initial NaN.
        let lowest_mm = |height_of: fn(&Corners<f32>) -> f32| {
            samples[lap.clone()]
                .iter()
                .map(|sample| height_of(&sample.ride_height_mm))
                .fold(f32::NAN, f32::min)
        };

        Self {
            lap: first.lap,
            lap_time_s: end_time_s - first.session_time_s,
            dips: Corners {
                left_front: dips(|corners| corners.left_front),
                right_front: dips(|corners| corners.right_front),
                left_rear: dips(|corners| corners.left_rear),
                right_rear: dips(|corners| corners.right_rear),
            },
            lowest_mm: Corners {
                left_front: lowest_mm(|corners| corners.left_front),
                right_front: lowest_mm(|corners| corners.right_front),
                left_rear: lowest_mm(|corners| corners.left_rear),
                right_rear: lowest_mm(|corners| corners.right_rear),
            },
            samples: lap,
        }
    }
}

/// Tells if the car drove from line to line on the track, with no pit road.
fn is_full_lap(lap: &[Sample]) -> bool {
    let start = lap
        .iter()
        .take(MAX_LINE_LAG_SAMPLES + 1)
        .position(|sample| sample.lap_fraction <= LINE_TOLERANCE);
    let samples_after_end = lap
        .iter()
        .rev()
        .take(MAX_LINE_LAG_SAMPLES + 1)
        .position(|sample| sample.lap_fraction >= 1.0 - LINE_TOLERANCE);
    let (Some(start), Some(samples_after_end)) = (start, samples_after_end) else {
        return false;
    };
    // In a very short lap, the sample at the start can come after the sample at the end.
    let end = lap.len() - samples_after_end;
    if start >= end {
        return false;
    }

    lap.iter()
        .all(|sample| sample.is_on_track && !sample.is_on_pit_road)
        && lap[start..end]
            .windows(2)
            .all(|pair| (pair[1].lap_fraction - pair[0].lap_fraction).abs() <= MAX_FRACTION_STEP)
}

fn mean_speed_mps(lap: &[Sample]) -> f32 {
    lap.iter().map(|sample| sample.speed_mps).sum::<f32>() / lap.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAP_SAMPLES: usize = 500;
    const CLEAR_MM: f32 = 5.0;

    /// Adds samples that go from `from` to `to`, in steps of `1 / LAP_SAMPLES` of a lap
    /// and one second. The time continues from the last sample.
    fn drive(samples: &mut Vec<Sample>, lap: i32, from: usize, to: usize, speed_mps: f32) {
        let start_s = samples.last().map_or(0.0, |last| last.session_time_s + 1.0);
        samples.extend((from..to).enumerate().map(|(offset, step)| Sample {
            session_time_s: start_s + offset as f64,
            lap,
            lap_fraction: step as f32 / (LAP_SAMPLES - 1) as f32,
            speed_mps,
            is_on_track: true,
            ride_height_mm: Corners {
                left_front: CLEAR_MM,
                right_front: CLEAR_MM,
                left_rear: CLEAR_MM,
                right_rear: CLEAR_MM,
            },
            ..Sample::default()
        }));
    }

    fn drive_laps(speeds_mps: &[f32]) -> Vec<Sample> {
        let mut samples = Vec::new();
        for (lap, speed_mps) in (1..).zip(speeds_mps) {
            drive(&mut samples, lap, 0, LAP_SAMPLES, *speed_mps);
        }
        samples
    }

    fn measure(samples: Vec<Sample>) -> Vec<LapRideHeight> {
        LapRideHeight::all(&Recording {
            track_name: "Test oval".to_owned(),
            is_fixed_setup: true,
            samples,
        })
    }

    fn lap_numbers(samples: Vec<Sample>) -> Vec<i32> {
        measure(samples).iter().map(|lap| lap.lap).collect()
    }

    #[test]
    fn empty_recording_has_no_laps() {
        assert_eq!(measure(Vec::new()), []);
    }

    #[test]
    fn measures_each_corner() {
        let mut samples = drive_laps(&[95.0]);
        samples[10].ride_height_mm.left_front = DIP_HEIGHT_MM;
        samples[11].ride_height_mm.left_front = -2.0;
        samples[13].ride_height_mm.left_front = DIP_HEIGHT_MM;
        samples[20].ride_height_mm.right_front = -3.0;
        samples[30].ride_height_mm.left_rear = 0.5;
        samples[40].ride_height_mm.right_rear = -4.0;
        samples[42].ride_height_mm.right_rear = -5.0;
        samples[44].ride_height_mm.right_rear = -4.0;
        drive(&mut samples, 2, 0, 1, 95.0);

        assert_eq!(
            measure(samples),
            [LapRideHeight {
                lap: 1,
                samples: 0..LAP_SAMPLES,
                lap_time_s: LAP_SAMPLES as f64,
                dips: Corners {
                    left_front: 2,
                    right_front: 1,
                    left_rear: 0,
                    right_rear: 3,
                },
                lowest_mm: Corners {
                    left_front: -2.0,
                    right_front: -3.0,
                    left_rear: 0.5,
                    right_rear: -5.0,
                },
            }]
        );
    }

    #[test]
    fn dip_over_the_line_counts_in_the_lap_where_it_starts() {
        let mut samples = drive_laps(&[95.0, 95.0]);
        for sample in &mut samples[LAP_SAMPLES - 2..LAP_SAMPLES + 2] {
            sample.ride_height_mm.left_front = -1.0;
        }

        let laps = measure(samples);
        let dips: Vec<usize> = laps.iter().map(|lap| lap.dips.left_front).collect();
        let lowest_mm: Vec<f32> = laps.iter().map(|lap| lap.lowest_mm.left_front).collect();
        assert_eq!(dips, [1, 0]);
        assert_eq!(lowest_mm, [-1.0, -1.0]);
    }

    #[test]
    fn dip_on_the_first_sample_of_the_recording_counts() {
        let mut samples = drive_laps(&[95.0]);
        samples[0].ride_height_mm.left_front = -1.0;

        assert_eq!(measure(samples)[0].dips.left_front, 1);
    }

    #[test]
    fn nan_height_is_not_a_dip() {
        let mut samples = drive_laps(&[95.0]);
        samples[0].ride_height_mm.left_front = f32::NAN;
        samples[5].ride_height_mm.left_front = -1.0;
        samples[6].ride_height_mm.left_front = f32::NAN;
        for sample in &mut samples {
            sample.ride_height_mm.right_front = f32::NAN;
        }

        let lap = &measure(samples)[0];
        assert_eq!((lap.dips.left_front, lap.dips.right_front), (1, 0));
        assert_eq!(lap.lowest_mm.left_front, -1.0);
        assert!(lap.lowest_mm.right_front.is_nan());
    }

    #[test]
    fn drops_slow_laps_on_short_and_long_tracks() {
        // The rolling start and the lap in traffic are slower, but they stay in the list.
        assert_eq!(
            lap_numbers(drive_laps(&[41.0, 45.0, 26.0, 40.0])),
            [1, 2, 4]
        );
        assert_eq!(
            lap_numbers(drive_laps(&[88.0, 95.0, 65.0, 33.0, 85.0])),
            [1, 2, 5]
        );
    }

    #[test]
    fn drops_partial_laps() {
        let mut samples = Vec::new();
        drive(&mut samples, 0, 20, LAP_SAMPLES, 95.0);
        drive(&mut samples, 1, 0, LAP_SAMPLES, 95.0);
        drive(&mut samples, 2, 0, LAP_SAMPLES / 2, 95.0);

        assert_eq!(lap_numbers(samples), [1]);
    }

    #[test]
    fn drops_a_lap_of_two_samples_at_the_line() {
        let mut samples = drive_laps(&[95.0]);
        drive(&mut samples, 2, LAP_SAMPLES - 1, LAP_SAMPLES, 95.0);
        drive(&mut samples, 2, 0, 1, 95.0);
        drive(&mut samples, 3, 1, LAP_SAMPLES / 2, 95.0);

        assert_eq!(lap_numbers(samples), [1]);
    }

    #[test]
    fn drops_laps_on_pit_road_or_off_track() {
        let mut samples = drive_laps(&[95.0, 95.0, 95.0]);
        samples[LAP_SAMPLES - 1].is_on_pit_road = true;
        samples[LAP_SAMPLES + 50].is_on_track = false;

        assert_eq!(lap_numbers(samples), [3]);
    }

    #[test]
    fn drops_a_lap_with_a_jump_in_position() {
        let mut samples = Vec::new();
        drive(&mut samples, 1, 0, 50, 95.0);
        drive(&mut samples, 1, 150, LAP_SAMPLES, 95.0);
        drive(&mut samples, 2, 0, LAP_SAMPLES, 95.0);

        assert_eq!(lap_numbers(samples), [2]);
    }

    #[test]
    fn keeps_laps_when_the_lap_number_changes_late_or_early() {
        let mut samples = drive_laps(&[95.0, 95.0, 95.0]);
        for sample in &mut samples[LAP_SAMPLES..LAP_SAMPLES + 2] {
            sample.lap = 1;
        }
        for sample in &mut samples[2 * LAP_SAMPLES - 2..2 * LAP_SAMPLES] {
            sample.lap = 3;
        }

        assert_eq!(lap_numbers(samples), [1, 2, 3]);
    }

    #[test]
    fn repeated_lap_numbers_are_separate_laps() {
        let mut samples = drive_laps(&[95.0, 95.0]);
        samples.extend(drive_laps(&[95.0]));
        samples.extend(drive_laps(&[95.0]));

        let laps: Vec<(i32, Range<usize>, f64)> = measure(samples)
            .into_iter()
            .map(|lap| (lap.lap, lap.samples, lap.lap_time_s))
            .collect();
        // The last sample gives the end time when the session time goes back.
        assert_eq!(
            laps,
            [
                (1, 0..500, 500.0),
                (2, 500..1000, 499.0),
                (1, 1000..1500, 499.0),
                (1, 1500..2000, 499.0),
            ]
        );
    }
}
