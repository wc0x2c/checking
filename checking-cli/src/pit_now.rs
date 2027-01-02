//! The PIT NOW plan: what occurs if the car stops at the end of the current lap.

use checking_fuel::{AppState, laps_on_fuel};

use crate::strategy::{MIN_RATE, Rates, drivable_rate};

/// The plan for a stop at the end of the current lap, at the reference fuel rate.
#[derive(Clone, Debug, PartialEq)]
pub struct PitNow {
    /// The lap of each stop. The first is the stop at the end of the current lap.
    pub pit_laps: Vec<i32>,
    pub need: StopNeed,
    /// Liters to add at the first stop, on top of the fuel that is then in the tank. It is
    /// sufficient to drive at `burn_target`.
    pub fuel_to_add: f32,
    /// The highest fuel per lap after the stop that adds no more stops. It is not higher than the
    /// fuel use that this driver can get.
    pub burn_target: f32,
    /// The fuel per lap that removes one of the later stops. `None` if there is no later stop, or
    /// if the target is below the LOW rate.
    pub save_target: Option<f32>,
    /// The first lap for a stop that needs fewer stops in total than a stop now. `None` if a wait
    /// saves no stop.
    pub wait_until_lap: Option<i32>,
}

impl PitNow {
    /// Returns `None` when there is no fuel rate, when the current lap is the last lap, or when a
    /// full tank is not sufficient for one lap.
    pub fn new(state: &AppState, rates: &Rates, capacity: f32, extra_liters: f32) -> Option<Self> {
        let rate = rates.reference().filter(|rate| *rate >= MIN_RATE)?;
        let pit_lap = state.current_lap;
        let total_laps = state.get_effective_total_laps();
        let laps_after = u32::try_from(total_laps - pit_lap)
            .ok()
            .filter(|laps| *laps > 0)?;

        let usable = capacity - extra_liters;
        let laps_per_tank = laps_on_fuel(usable, rate) as u32;
        if laps_per_tank == 0 {
            return None;
        }
        let stops = laps_after.div_ceil(laps_per_tank);
        let later_stops = stops - 1;
        // Stints of equal length let the car use the most fuel per lap.
        let laps_per_stint = laps_after.div_ceil(stops);

        let fuel_after_lap = state.fuel_after_lap(rate);
        let fuel_at_stop = fuel_after_lap.max(0.0);
        let fuel_to_flag = |rate: f32| laps_after as f32 * rate + extra_liters;
        let need = if fuel_after_lap < 0.0 {
            StopNeed::OutOfReach
        } else if state.needs_stop(rate, extra_liters) {
            StopNeed::Needed
        } else {
            StopNeed::NotNeeded
        };

        // `stops` full tanks are sufficient at `rate`, so a lower target is only a rounding error.
        let burn_target = (usable / laps_per_stint as f32)
            .min(drivable_rate(rate, rates.push))
            .max(rate);
        let save_target = (later_stops > 0)
            .then(|| usable / laps_after.div_ceil(later_stops) as f32)
            .filter(|target| rates.low.is_some_and(|low| *target >= low));

        // From this lap, the later stops are sufficient without the stop now.
        let fewer_stops_lap = total_laps - (later_stops * laps_per_tank) as i32;
        let fuel_to_wait = (fewer_stops_lap - pit_lap) as f32 * rate + extra_liters;
        let can_wait = later_stops > 0 && fuel_to_wait <= fuel_at_stop;

        Some(Self {
            pit_laps: (0..stops)
                .map(|stop| pit_lap + (stop * laps_per_stint) as i32)
                .collect(),
            need,
            fuel_to_add: (fuel_to_flag(burn_target).min(capacity) - fuel_at_stop).max(0.0),
            burn_target,
            save_target,
            wait_until_lap: can_wait.then_some(fewer_stops_lap),
        })
    }
}

/// If the car must stop to get to the flag at the reference rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopNeed {
    /// The fuel in the car is sufficient to the flag.
    NotNeeded,
    Needed,
    /// The fuel in the car does not last to the end of the current lap.
    OutOfReach,
}

#[cfg(test)]
mod tests {
    use bolero::check;
    use checking_fuel::PlanStart;

    use super::*;
    use crate::scenario::Scenario;
    use crate::strategy::simulate_plan;
    use crate::testing::floats;

    const CAPACITY: f32 = 52.5;
    const RESERVE: f32 = 2.5;
    const RATES: Rates = Rates {
        low: Some(2.25),
        avg: Some(2.5),
        push: Some(4.0),
        max: Some(4.5),
    };

    /// A car in the middle of lap 12.
    fn mid_lap_12(total_laps: i32, fuel_level: f32) -> AppState {
        let mut state = Scenario::MidRace.build();
        state.latest_frame.session_laps_total = total_laps;
        state.latest_frame.lap_dist_pct = 0.5;
        state.latest_frame.fuel_level = fuel_level;
        state
    }

    #[test]
    fn one_tank_to_the_flag() {
        let state = mid_lap_12(22, 10.0);

        // The raw burn target is 5 L/lap, which is more than PUSH. At PUSH, 10 laps need 40 L and the
        // reserve. The car has 8.75 L at the stop.
        assert_eq!(
            PitNow::new(&state, &RATES, CAPACITY, RESERVE),
            Some(PitNow {
                pit_laps: vec![12],
                need: StopNeed::Needed,
                fuel_to_add: 33.75,
                burn_target: 4.0,
                save_target: None,
                wait_until_lap: None,
            })
        );
    }

    #[test]
    fn two_later_stops_with_a_save_target_and_a_wait() {
        let state = mid_lap_12(53, 42.0);

        // 41 laps need three tanks of 14 laps, or two tanks of 21 laps to save a stop.
        assert_eq!(
            PitNow::new(&state, &RATES, CAPACITY, RESERVE),
            Some(PitNow {
                pit_laps: vec![12, 26, 40],
                need: StopNeed::Needed,
                fuel_to_add: 11.75,
                burn_target: 50.0 / 14.0,
                save_target: Some(50.0 / 21.0),
                wait_until_lap: Some(13),
            })
        );
    }

    #[test]
    fn exactly_two_tanks_need_one_later_stop() {
        let plan = PitNow::new(&mid_lap_12(52, 42.0), &RATES, CAPACITY, RESERVE).unwrap();

        assert_eq!(plan.pit_laps, [12, 32]);
        assert_eq!(plan.burn_target, 2.5);
    }

    /// Here `usable / rate` rounds up to 9 laps, but `usable / 9` is a little below the rate.
    #[test]
    fn rounding_does_not_put_the_burn_target_below_the_rate() {
        let rate = (50.0_f32 / 9.0).next_up();
        let rates = Rates {
            avg: Some(rate),
            ..RATES
        };
        let plan = PitNow::new(&mid_lap_12(21, 42.0), &rates, CAPACITY, RESERVE).unwrap();

        assert_eq!(plan.pit_laps, [12]);
        assert_eq!(plan.burn_target, rate);
    }

    #[test]
    fn no_save_target_below_low_or_without_low() {
        let state = mid_lap_12(53, 42.0);
        for low in [Some(2.4), None] {
            let rates = Rates { low, ..RATES };
            let plan = PitNow::new(&state, &rates, CAPACITY, RESERVE).unwrap();
            assert_eq!(plan.save_target, None, "LOW {low:?}");
        }
    }

    #[test]
    fn a_wait_keeps_the_reserve() {
        // The car uses 1.25 L to the end of lap 12. Then lap 13 needs 2.5 L and the reserve.
        for (fuel_level, wait_until_lap) in [(6.25, Some(13)), (6.0, None)] {
            let state = mid_lap_12(53, fuel_level);
            let plan = PitNow::new(&state, &RATES, CAPACITY, RESERVE).unwrap();
            assert_eq!(plan.wait_until_lap, wait_until_lap, "{fuel_level} L");
        }
    }

    /// iRacing can report -1 for a car that is not on the track.
    #[test]
    fn a_position_outside_the_lap_is_the_start_of_the_lap() {
        let mut state = mid_lap_12(22, 10.0);
        state.latest_frame.lap_dist_pct = -1.0;
        let plan = PitNow::new(&state, &RATES, CAPACITY, RESERVE).unwrap();

        // The car has 7.5 L at the stop.
        assert_eq!(plan.fuel_to_add, 35.0);
    }

    #[test]
    fn an_empty_tank_at_the_stop_takes_a_full_tank() {
        let plan = PitNow::new(&mid_lap_12(53, 0.5), &RATES, CAPACITY, RESERVE).unwrap();

        assert_eq!(plan.fuel_to_add, CAPACITY);
    }

    #[test]
    fn need_follows_the_fuel_in_the_car() {
        // The car uses 1.25 L to the end of lap 12. Then 10 laps need 25 L.
        for (fuel_level, need) in [
            (26.25, StopNeed::NotNeeded),
            (26.0, StopNeed::Needed),
            (1.25, StopNeed::Needed),
            (1.0, StopNeed::OutOfReach),
        ] {
            let state = mid_lap_12(22, fuel_level);
            let plan = PitNow::new(&state, &RATES, CAPACITY, RESERVE).unwrap();
            assert_eq!(plan.need, need, "{fuel_level} L");
        }
    }

    #[test]
    fn no_plan_without_a_rate_a_next_lap_or_a_sufficient_tank() {
        let no_rates = Rates {
            low: None,
            avg: None,
            push: None,
            max: None,
        };
        let zero_rate = Rates {
            avg: Some(0.0),
            ..RATES
        };
        let state = mid_lap_12(53, 42.0);

        assert_eq!(PitNow::new(&state, &no_rates, CAPACITY, RESERVE), None);
        assert_eq!(PitNow::new(&state, &zero_rate, CAPACITY, RESERVE), None);
        assert_eq!(PitNow::new(&state, &RATES, 4.9, RESERVE), None);
        assert_eq!(PitNow::new(&state, &RATES, 1.0, RESERVE), None);
        for total_laps in [11, 12] {
            let state = mid_lap_12(total_laps, 42.0);
            assert_eq!(PitNow::new(&state, &RATES, CAPACITY, RESERVE), None);
        }
    }

    #[test]
    fn a_tank_for_exact_laps_has_no_extra_stop() {
        check!()
            .with_generator((1i32..60, floats(5.0f32, 120.0), 1i32..4))
            .cloned()
            .for_each(|(laps_per_tank, capacity, tanks)| {
                let rates = Rates {
                    avg: Some(capacity / laps_per_tank as f32),
                    ..RATES
                };
                let state = mid_lap_12(12 + laps_per_tank * tanks, 0.0);
                let plan = PitNow::new(&state, &rates, capacity, 0.0).unwrap();

                assert_eq!(plan.pit_laps.len() as i32, tanks);
            });
    }

    #[test]
    fn the_plan_is_feasible() {
        check!()
            .with_generator((
                13i32..300,
                floats(0.0f32, 1.0),
                floats(0.0f32, 1.0),
                floats(20.0f32, 120.0),
                floats(0.0f32, 5.0),
                floats(0.5f32, 8.0),
                floats(0.9f32, 1.5),
            ))
            .cloned()
            .for_each(
                |(total_laps, lap_dist_pct, fuel_fraction, capacity, reserve, rate, push_ratio)| {
                    let mut state = mid_lap_12(total_laps, fuel_fraction * capacity);
                    state.latest_frame.lap_dist_pct = lap_dist_pct;
                    let rates = Rates {
                        low: Some(rate * 0.8),
                        avg: Some(rate),
                        push: Some(rate * push_ratio),
                        max: None,
                    };
                    let plan = PitNow::new(&state, &rates, capacity, reserve).unwrap();
                    let fuel_at_stop =
                        (state.latest_frame.fuel_level - rate * (1.0 - lap_dist_pct)).max(0.0);
                    let usable = (capacity - reserve) * 1.00001;
                    let stint_ends = || plan.pit_laps.iter().skip(1).copied().chain([total_laps]);

                    // Each stint has at least one lap, and it fits in the usable tank.
                    assert_eq!(plan.pit_laps[0], 12);
                    for (start, end) in plan.pit_laps.iter().zip(stint_ends()) {
                        assert!(*start < end);
                        assert!((end - start) as f32 * plan.burn_target <= usable);
                    }

                    // The first fill fits in the tank, and it is sufficient for the first stint.
                    let filled = fuel_at_stop + plan.fuel_to_add;
                    let first_stint = stint_ends().next().unwrap() - 12;
                    assert!(filled <= capacity * 1.00001);
                    assert!(filled * 1.00001 >= first_stint as f32 * rate + reserve);
                    let burn_to_flag = (total_laps - 12) as f32 * plan.burn_target + reserve;
                    assert!(filled * 1.00001 >= burn_to_flag.min(capacity));

                    // The targets get to the flag with the stops that they promise.
                    let stops = plan.pit_laps.len() as i32;
                    let laps_after = total_laps - 12;
                    let stops_at = |rate: f32| {
                        (laps_after as f32 / laps_on_fuel(usable, rate).floor()).ceil() as i32
                    };
                    assert!(plan.burn_target >= rate);
                    assert!(stops_at(plan.burn_target) <= stops);
                    if let Some(save_target) = plan.save_target {
                        assert!(save_target < rate);
                        assert!(stops_at(save_target) < stops);
                    }

                    // The other views agree with the need.
                    let (last_stop, _) = state.calculate_pit_strategy(rate, capacity, reserve);
                    state.plan_start = PlanStart {
                        fuel_level: state.latest_frame.fuel_level,
                        lap_position: state.get_current_lap_fractional(),
                    };
                    let is_needed = plan.need != StopNeed::NotNeeded;
                    assert_eq!(last_stop > 0, is_needed);
                    assert_eq!(
                        simulate_plan(&state, rate, capacity, reserve).num_stops > 0,
                        is_needed
                    );

                    // Try each lap that the fuel in the car can get to.
                    let laps_per_tank = laps_on_fuel(capacity - reserve, rate) as i32;
                    let first_better_lap = (13..total_laps)
                        .take_while(|lap| (lap - 12) as f32 * rate + reserve <= fuel_at_stop)
                        .find(|lap| (total_laps - lap - 1) / laps_per_tank + 1 < stops);
                    assert_eq!(plan.wait_until_lap, first_better_lap);
                },
            );
    }
}
