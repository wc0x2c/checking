//! Strategy engine: the derived numbers for a crew chief.
//!
//! `checking-fuel` answers the question "with this fuel per lap, what occurs?". A crew chief asks the
//! opposite question: "what must I do to get a better result?" This module calculates those
//! answers: the fuel per lap that keeps the stop count, and the lap window for a stop.
//!
//! The Fuel tab and the overlays call this module directly. It has no UI code, so the unit tests
//! run the same code as the GUI. The tab and the overlays all read from here, so they always
//! agree. All functions are pure: `&AppState` in, plain data out.

use checking_fuel::{AppState, PlanStart, SimulationResult, laps_on_fuel};

/// Minimum fuel per lap rate that the code can divide by. It covers the `unknown estimate` and
/// `zero rate` cases, so that the code does not need `> 0.0` checks in many locations.
pub(crate) const MIN_RATE: f32 = 0.001;

/// Largest fraction above the current rate to report as push room. Use it only when there is no
/// measured PUSH rate for this driver.
///
/// The stop count is a step function, so the rate at which the next stop occurs can be much higher than any pace that a
/// driver can hold. A one-stop plan with a large tank reports "+35% push room" because the second
/// stop does not occur until that rate. A driver cannot use 35% more fuel per lap by pushing. Above
/// this limit, the correct report is "the plan does not limit you", and not a number that tells the
/// driver to use fuel that the stint does not have.
///
/// Use the PUSH rate and not this constant when PUSH is available. PUSH is the average of the green
/// laps of this driver with the highest fuel use, so it is measured data. This constant is only an
/// estimate.
const MAX_REPORTABLE_HEADROOM_FRAC: f32 = 0.15;

/// The result of one fuel per lap rate for the remainder of the race.
#[derive(Debug, Clone)]
pub struct StrategyOutcome {
    /// Name of the source rate: "LOW", "AVG", "PUSH", "MAX" or "custom".
    pub label: String,
    pub fuel_per_lap: f32,
    /// Number of laps for this tank at this rate.
    pub laps_on_current_fuel: f32,
    /// Liters to add at the first stop, with the tank capacity as the limit. `None` if no stop is
    /// necessary.
    pub fuel_at_first_stop: Option<f32>,
}

/// The lap range for a stop, in which the car does not run out of fuel and does not need an extra
/// splash. This shows the difference between "pit now" and "you have a window of five laps, so use
/// the caution if it occurs".
#[derive(Debug, Clone, PartialEq)]
pub struct PitWindow {
    /// First useful lap for the stop. A refuel before this lap adds one more stop, because the tank
    /// cannot hold enough fuel.
    pub earliest_lap: i32,
    /// Last lap on which a stop is possible. After this lap, the fuel runs out.
    pub latest_lap: i32,
}

/// The highest rate that keeps a given stop count. It answers "how much harder can I push before it
/// costs a stop".
///
/// It tells what extra fuel the driver can use before a stop is added.
#[derive(Debug, Clone, PartialEq)]
pub struct MaxSustainableRate {
    /// The highest fuel per lap that still finishes with the stop count of the reference rate.
    pub fuel_per_lap: f32,
    /// True when the step edge is above the fuel use that this driver can get. This limit is the
    /// measured PUSH pace, or the drivable fraction fallback before there are sufficient green
    /// laps. Then `fuel_per_lap` is this limit and not the edge, and the stop count stays the same
    /// at full push. Show "fuel is not the limit" and not the raw edge, because the raw edge tells
    /// the driver to use fuel that the stint does not have.
    pub unconstrained: bool,
}

/// All derived results together.
#[derive(Debug, Clone)]
pub struct StrategyAnalysis {
    pub laps_to_go: f32,
    pub outcomes: Vec<StrategyOutcome>,
    /// The highest rate that keeps the stop count of the reference strategy.
    pub max_sustainable: Option<MaxSustainableRate>,
}

/// The four named fuel per lap estimates, from the lowest fuel use to the highest.
pub struct Rates {
    pub low: Option<f32>,
    pub avg: Option<f32>,
    pub push: Option<f32>,
    pub max: Option<f32>,
}

impl Rates {
    pub fn from_state(state: &AppState, total_laps: i32) -> Self {
        Self {
            low: state.avg_fuel_low_pct_of_total(total_laps),
            avg: state.avg_fuel_pct_of_total(total_laps),
            push: state.avg_fuel_push_pct_of_total(total_laps),
            max: state.max_fuel_usage(),
        }
    }

    /// The rate that the code uses as the current pace of the driver. AVG is the default. If it is
    /// not available, use the next rate in the list, so that a session with little data can still
    /// be analyzed.
    pub fn reference(&self) -> Option<f32> {
        self.avg.or(self.push).or(self.low).or(self.max)
    }

    fn labeled(&self) -> Vec<(&'static str, f32)> {
        [
            ("LOW", self.low),
            ("AVG", self.avg),
            ("PUSH", self.push),
            ("MAX", self.max),
        ]
        .into_iter()
        .filter_map(|(name, v)| v.filter(|v| *v >= MIN_RATE).map(|v| (name, v)))
        .collect()
    }
}

/// Calculates the result of one rate. The Fuel tab and the overlays both use it, so they always
/// agree.
pub fn evaluate_rate(
    state: &AppState,
    label: &str,
    fuel_per_lap: f32,
    capacity: f32,
    extra_liters: f32,
) -> StrategyOutcome {
    let (pit_lap, pit_fill) = state.calculate_pit_strategy(fuel_per_lap, capacity, extra_liters);

    StrategyOutcome {
        label: label.to_string(),
        fuel_per_lap,
        laps_on_current_fuel: state.laps_remaining(fuel_per_lap),
        fuel_at_first_stop: (pit_lap > 0).then_some(pit_fill),
    }
}

/// Simulates the remainder of the race at a rate. Each refuel includes the reserve.
///
/// The simulation starts at the start of the lap, because the fuel use is not even in a lap. From the
/// position of the car, a result near a limit would change many times in a lap.
pub fn simulate_plan(
    state: &AppState,
    fuel_per_lap: f32,
    capacity: f32,
    extra_liters: f32,
) -> SimulationResult {
    checking_fuel::simulate_race_strategy(
        state.plan_start.fuel_level,
        state.plan_start.lap_position,
        state.get_effective_total_laps(),
        fuel_per_lap,
        (capacity - extra_liters).max(0.0),
    )
}

/// Finds the highest fuel per lap that `keeps_plan` accepts, up to `upper`, with a binary search.
/// Returns `None` if no useful rate is accepted.
///
/// The function searches and does not solve. The stop count is a step function of the rate, and the
/// simulation already has the tank limit and the partial lap rules. A closed form inverse must copy
/// those rules, and the copy can become different.
fn highest_rate<F: Fn(f32) -> bool>(upper: f32, keeps_plan: F) -> Option<f32> {
    let mut lo = MIN_RATE;
    if !keeps_plan(lo) {
        return None;
    }
    let mut hi = upper;
    if keeps_plan(hi) {
        return Some(hi);
    }

    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if keeps_plan(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(lo)
}

/// The highest rate that still finishes with the current number of stops.
///
/// The function searches above the reference for the fuel budget that the current plan allows. If a
/// driver saves fuel and the stop count does not change, the driver loses lap time and gets nothing.
/// The stop count alone does not show this. Only the difference between the two rates shows it.
///
/// The plan and `unconstrained` change only at the start of a lap or at a stop. The rate keeps the
/// reserve at the finish and includes the fuel that the car used in this lap, so it can be below the
/// reference.
///
/// Returns `None` when the reference rate cannot finish, because then the push margin has no
/// meaning.
///
/// `push` is the measured PUSH rate, if the session has one. It is the upper limit of the report,
/// because it is the highest fuel use of this driver in this session. A margin above it is for a
/// lap that the driver did not drive. Before there are sufficient green laps, pass `None`, and the
/// drivable fraction constant replaces it.
pub fn compute_max_sustainable(
    state: &AppState,
    reference: f32,
    push: Option<f32>,
    capacity: f32,
    extra_liters: f32,
) -> Option<MaxSustainableRate> {
    if reference < MIN_RATE {
        return None;
    }
    let plan = simulate_plan(state, reference, capacity, extra_liters);
    if !plan.can_finish {
        return None;
    }

    // The search goes up to two times the reference. This is much higher than any real push lap, so
    // the range always contains the real answer.
    let upper = reference * 2.0;
    let highest_rate_from = |fuel_level: f32, lap_position: f32| {
        highest_rate(upper, |rate| {
            let result = checking_fuel::simulate_race_strategy(
                fuel_level - extra_liters,
                lap_position,
                state.get_effective_total_laps(),
                rate,
                capacity - extra_liters,
            );
            result.can_finish && result.num_stops <= plan.num_stops
        })
    };
    let PlanStart {
        fuel_level,
        lap_position,
    } = state.plan_start;
    let lap_start_rate = highest_rate_from(fuel_level, lap_position)?;
    let current_rate = highest_rate_from(
        state.latest_frame.fuel_level,
        state.get_current_lap_fractional(),
    )?;

    // Above the drivable rate, the step edge is real but it is not a useful target. It tells that the
    // next stop is far away, not that the driver can hold this pace.
    let drivable = drivable_rate(reference, push);
    Some(MaxSustainableRate {
        fuel_per_lap: lap_start_rate.min(current_rate).min(drivable),
        unconstrained: lap_start_rate > drivable,
    })
}

/// The highest fuel per lap that this driver can get.
///
/// PUSH is the average of the green laps with the highest fuel use, so it is measured data. But it
/// is a limit only when it is above `reference`. A driver who saved fuel in all of the session can
/// have PUSH at or below AVG, and that small sample does not show the real limit.
pub(crate) fn drivable_rate(reference: f32, push: Option<f32>) -> f32 {
    push.filter(|p| *p > reference)
        .unwrap_or(reference * (1.0 + MAX_REPORTABLE_HEADROOM_FRAC))
}

/// The lap range for one stop.
///
/// Latest: the last lap that the fuel lasts for, or the current lap if the fuel does not last to its
/// end. Earliest: the first lap on which a stop does not add one more stop to the race. Returns
/// `None` when no stop is necessary, on the last lap, and when a full tank is not sufficient for one
/// lap.
pub fn compute_pit_window(
    state: &AppState,
    reference: f32,
    capacity: f32,
    extra_liters: f32,
) -> Option<PitWindow> {
    if reference < MIN_RATE {
        return None;
    }
    let (latest, _) = state.calculate_pit_strategy(reference, capacity, extra_liters);
    if latest <= 0 {
        return None;
    }
    let next_stop = state.current_lap;

    // Number of laps for a full tank, minus the safety margin.
    let laps_on_full = laps_on_fuel((capacity - extra_liters).max(0.0), reference) as i32;

    if laps_on_full == 0 {
        return None;
    }

    // A stop on the latest lap needs the fewest tanks to get to the flag.
    let total_laps = state.get_effective_total_laps();
    let tanks = (total_laps - latest + laps_on_full - 1) / laps_on_full;
    let earliest = next_stop.max(total_laps - tanks * laps_on_full);

    Some(PitWindow {
        earliest_lap: earliest,
        latest_lap: latest,
    })
}

/// Makes the full analysis for the current state.
pub fn analyze(state: &AppState, extra_liters: f32, capacity: f32) -> StrategyAnalysis {
    let total_laps = state.get_effective_total_laps();
    let rates = Rates::from_state(state, total_laps);
    let reference = rates.reference();

    let outcomes: Vec<StrategyOutcome> = rates
        .labeled()
        .into_iter()
        .map(|(label, rate)| evaluate_rate(state, label, rate, capacity, extra_liters))
        .collect();

    StrategyAnalysis {
        laps_to_go: state.laps_to_go(),
        max_sustainable: reference
            .and_then(|r| compute_max_sustainable(state, r, rates.push, capacity, extra_liters)),
        outcomes,
    }
}

#[cfg(test)]
mod tests {
    use bolero::{check, generator::*};
    use checking_fuel::LapData;

    use super::*;
    use crate::scenario::Scenario;
    use crate::testing::floats;

    const CAP: f32 = 60.0;
    const MARGIN: f32 = 0.5;

    /// Number of stops at a rate, or `None` if the car cannot finish.
    fn stops_at(state: &AppState, fuel_per_lap: f32, capacity: f32) -> Option<i32> {
        let plan = simulate_plan(state, fuel_per_lap, capacity, MARGIN);
        plan.can_finish.then_some(plan.num_stops)
    }

    /// Moves the car, and starts the plan there.
    fn put_car(state: &mut AppState, lap: i32, lap_dist_pct: f32, fuel_level: f32) {
        state.current_lap = lap;
        state.latest_frame.lap_dist_pct = lap_dist_pct;
        state.latest_frame.fuel_level = fuel_level;
        state.plan_start = PlanStart {
            fuel_level,
            lap_position: state.get_current_lap_fractional(),
        };
    }

    /// The first refuel must fit in the tank, for all totals.
    #[test]
    fn first_stop_fill_never_exceeds_tank_capacity() {
        for scenario in [Scenario::MidRace, Scenario::Marginal, Scenario::LongRun] {
            let a = analyze(&scenario.build(), MARGIN, CAP);
            for o in &a.outcomes {
                if let Some(fill) = o.fuel_at_first_stop {
                    assert!(
                        fill <= CAP + 0.01,
                        "{} {}: first fill {fill:.1} L exceeds the {CAP:.0} L tank",
                        scenario.name(),
                        o.label,
                    );
                }
            }
        }
    }

    #[test]
    fn pit_window_is_ordered_and_within_the_race() {
        let state = Scenario::LongRun.build();
        let reference = Rates::from_state(&state, state.get_effective_total_laps())
            .reference()
            .unwrap();
        let w = compute_pit_window(&state, reference, CAP, MARGIN).unwrap();

        assert!(w.earliest_lap <= w.latest_lap, "{w:?}");
        assert!(w.latest_lap <= state.get_effective_total_laps(), "{w:?}");
    }

    /// Fuel for approximately one more lap: the stop cannot wait, and the window must show that. It
    /// must not show free laps.
    #[test]
    fn urgent_scenario_reports_an_immediate_stop() {
        let state = Scenario::Urgent.build();
        let reference = Rates::from_state(&state, state.get_effective_total_laps())
            .reference()
            .unwrap();
        let w = compute_pit_window(&state, reference, CAP, MARGIN).unwrap();

        let current_lap = state.get_current_lap_fractional().ceil() as i32;
        assert!(w.latest_lap <= current_lap, "{w:?}");
        assert_eq!(
            w.earliest_lap, w.latest_lap,
            "an urgent stop has no freedom: {w:?}"
        );
    }

    /// A timed race has no fixed lap count. The analysis must still have a result, from
    /// `session_laps_remain_ex` and not from `session_laps_total`.
    #[test]
    fn timed_session_still_produces_a_strategy() {
        let state = Scenario::Timed.build();
        let a = analyze(&state, MARGIN, CAP);
        let total_laps = state.get_effective_total_laps();

        // The value 32767 must never be in the output as a lap count.
        assert!(total_laps > 0 && total_laps < 1000, "{total_laps}");
        assert!(!a.outcomes.is_empty());
        assert!(a.laps_to_go > 0.0);
    }

    /// Caution laps use much less fuel. They must not be in the rate estimates. If they are, the
    /// strategy uses a number that the driver cannot hold after the race goes green again.
    #[test]
    fn yellow_laps_do_not_drag_down_the_rate_estimates() {
        let state = Scenario::Yellow.build();
        let reference = Rates::from_state(&state, state.get_effective_total_laps())
            .reference()
            .unwrap();

        // The two yellow laps used approximately 1.1 L and the green laps approximately 2.7 L. The
        // reference must use the green laps.
        assert!(
            reference > 2.0,
            "yellow laps leaked into the estimate: {reference:.3} L/lap",
        );
    }

    /// The LAPS LEFT overlays add the reserve to the margin to show the total spare fuel. That is
    /// correct only if the margin does not include the reserve.
    #[test]
    fn margin_is_net_of_the_reserve() {
        let state = Scenario::MidRace.build();
        let reference = Rates::from_state(&state, state.get_effective_total_laps())
            .reference()
            .unwrap();

        let (_, no_reserve) = state.calculate_fuel_margin(reference, 0.0);
        let (_, with_reserve) = state.calculate_fuel_margin(reference, MARGIN);

        // A reserve decreases the reported margin by exactly the reserve.
        assert!(
            (no_reserve - with_reserve - MARGIN).abs() < 0.01,
            "{no_reserve} vs {with_reserve}",
        );
    }

    #[test]
    fn analysis_survives_a_session_with_no_lap_data() {
        let state = Scenario::NoData.build();
        let a = analyze(&state, MARGIN, CAP);
        // There are no estimates, so there is no advice. The function must not panic or return
        // incorrect data.
        assert!(a.outcomes.is_empty());
        assert!(a.max_sustainable.is_none());
    }

    /// The budget rate must give the stop count that it reports, and it must be the edge of that
    /// step: a rate just above it must cost a stop. Without the second check, the function can
    /// return any low rate and pass.
    #[test]
    fn max_sustainable_is_the_edge_of_the_stop_count() {
        let state = Scenario::MidRace.build();
        let rates = Rates::from_state(&state, state.get_effective_total_laps());
        let reference = rates.reference().unwrap();

        let budget = compute_max_sustainable(&state, reference, rates.push, CAP, MARGIN)
            .expect("a running session has a stop count to hold");
        let stops = stops_at(&state, reference, CAP).unwrap();

        // In both branches, the reported rate must keep the stop count.
        assert_eq!(stops_at(&state, budget.fuel_per_lap, CAP), Some(stops));

        if budget.unconstrained {
            // Limited: the rate is the drivable limit and not the step edge, so a higher rate does
            // not have to cost a stop. The rate must be exactly the limit: the measured PUSH pace
            // if there is one, else the drivable fraction fallback.
            let expected = rates
                .push
                .filter(|p| *p > reference)
                .unwrap_or(reference * (1.0 + MAX_REPORTABLE_HEADROOM_FRAC));
            assert!(
                (budget.fuel_per_lap - expected).abs() < 0.01,
                "capped budget should sit at the drivable ceiling {:.4}, got {:.4}",
                expected,
                budget.fuel_per_lap,
            );
        } else {
            // Not limited: this is the edge, so a rate just above it costs a stop.
            assert!(
                stops_at(&state, budget.fuel_per_lap * 1.02, CAP).is_none_or(|more| more > stops),
                "{:.4} should be the highest rate holding {} stops",
                budget.fuel_per_lap,
                stops,
            );
        }
    }

    /// Regression test. MidRace is a
    /// one-stop plan. Its second stop occurs only at 3.50 L/lap, and the pace is 2.60 L/lap. A
    /// report of the raw +34.6% tells the driver to use fuel that no driver can use by pushing.
    #[test]
    fn reported_push_room_is_drivable() {
        for scenario in [
            Scenario::MidRace,
            Scenario::Marginal,
            Scenario::LongRun,
            Scenario::Timed,
            Scenario::Yellow,
            Scenario::Urgent,
        ] {
            let state = scenario.build();
            let rates = Rates::from_state(&state, state.get_effective_total_laps());
            let Some(reference) = rates.reference() else {
                continue;
            };
            let Some(budget) = compute_max_sustainable(&state, reference, rates.push, CAP, MARGIN)
            else {
                continue;
            };

            // The limit is the measured PUSH pace of this driver if there is one, else the drivable
            // fraction fallback. The report must not be more than this limit.
            let ceiling = rates
                .push
                .filter(|p| *p > reference)
                .unwrap_or(reference * (1.0 + MAX_REPORTABLE_HEADROOM_FRAC));
            assert!(
                budget.fuel_per_lap <= ceiling + 0.01,
                "{:?}: reported {:.4} L/lap of push room, above the drivable ceiling {:.4}",
                scenario,
                budget.fuel_per_lap,
                ceiling,
            );
        }
    }

    /// The budget is an upper limit, so it can never be below the rate that it came from. If it is,
    /// the current pace keeps a stop count that the "maximum" for that count cannot keep.
    #[test]
    fn max_sustainable_is_never_below_the_reference() {
        for scenario in [Scenario::MidRace, Scenario::LongRun] {
            let state = scenario.build();
            let rates = Rates::from_state(&state, state.get_effective_total_laps());
            let reference = rates.reference().unwrap();

            let budget =
                compute_max_sustainable(&state, reference, rates.push, CAP, MARGIN).unwrap();
            assert!(
                budget.fuel_per_lap >= reference - 1e-4,
                "{:?}: budget {:.4} < reference {:.4}",
                scenario,
                budget.fuel_per_lap,
                reference,
            );
        }
    }

    /// The stint timeline draws one segment for each pit lap, so the pit laps must be in sequence
    /// and in the race. A pit lap after the flag or out of sequence makes a segment with zero or
    /// negative width. The GUI does not show it, but it is not correct.
    #[test]
    fn pit_laps_are_ordered_and_inside_the_race() {
        for scenario in [
            Scenario::MidRace,
            Scenario::Marginal,
            Scenario::LongRun,
            Scenario::Timed,
            Scenario::Yellow,
            Scenario::Urgent,
        ] {
            let state = scenario.build();
            let total = state.get_effective_total_laps();
            let a = analyze(&state, MARGIN, CAP);

            for o in &a.outcomes {
                let sim = checking_fuel::simulate_race_strategy(
                    state.latest_frame.fuel_level,
                    state.get_current_lap_fractional(),
                    total,
                    o.fuel_per_lap,
                    CAP,
                );
                if !sim.can_finish {
                    continue;
                }
                let laps: Vec<i32> = sim.pit_details.iter().map(|(l, _)| *l).collect();
                assert_eq!(
                    laps.len(),
                    sim.num_stops as usize,
                    "{:?}/{}: {} stops but {} pit laps",
                    scenario,
                    o.label,
                    sim.num_stops,
                    laps.len(),
                );
                for w in laps.windows(2) {
                    assert!(
                        w[0] <= w[1],
                        "{:?}/{}: {laps:?} out of order",
                        scenario,
                        o.label
                    );
                }
                for l in &laps {
                    assert!(
                        *l >= 0 && *l <= total,
                        "{:?}/{}: pit lap {l} outside 0..={total}",
                        scenario,
                        o.label,
                    );
                }
            }
        }
    }

    /// A race of 40 laps with 42 L and 2.5 L/lap. A full tank of 60 L is sufficient for 23 laps.
    fn window_at(lap: i32, lap_dist_pct: f32, fuel_level: f32) -> PitWindow {
        let mut state = Scenario::MidRace.build();
        put_car(&mut state, lap, lap_dist_pct, fuel_level);
        compute_pit_window(&state, 2.5, CAP, MARGIN).unwrap()
    }

    #[test]
    fn the_window_opens_when_one_tank_gets_to_the_flag() {
        let expected = PitWindow {
            earliest_lap: 17,
            latest_lap: 28,
        };
        assert_eq!(window_at(12, 0.35, 42.0), expected);
    }

    #[test]
    fn the_window_waits_if_a_stop_now_adds_a_stop() {
        let mut state = Scenario::MidRace.build();
        state.latest_frame.session_laps_total = 60;
        put_car(&mut state, 12, 0.35, 42.0);

        // Two tanks are sufficient for 46 laps, so a stop before lap 14 needs a third one.
        let expected = PitWindow {
            earliest_lap: 14,
            latest_lap: 28,
        };
        assert_eq!(compute_pit_window(&state, 2.5, CAP, MARGIN), Some(expected));
    }

    #[test]
    fn the_window_is_not_behind_the_car() {
        let expected = PitWindow {
            earliest_lap: 12,
            latest_lap: 12,
        };
        assert_eq!(window_at(12, 0.35, 0.5), expected);
    }

    #[test]
    fn a_reserve_larger_than_the_tank_cannot_finish() {
        let mut state = Scenario::MidRace.build();
        put_car(&mut state, 12, 0.35, 42.0);
        let plan = simulate_plan(&state, 2.5, CAP, CAP + 1.0);

        assert!(!plan.can_finish);
        assert_eq!(plan.pit_details, [(28, 0.0)]);
        assert_eq!(compute_pit_window(&state, 2.5, CAP, CAP + 1.0), None);
    }

    #[test]
    fn no_budget_when_the_reference_cannot_finish() {
        let mut state = Scenario::MidRace.build();
        assert_eq!(
            compute_max_sustainable(&state, 2.5, None, 2.0, MARGIN),
            None
        );

        // The last lap needs 1.25 L, and there is no stop before the flag.
        put_car(&mut state, 40, 0.5, 1.0);
        assert_eq!(
            compute_max_sustainable(&state, 2.5, None, CAP, MARGIN),
            None
        );
    }

    /// On the last lap there is no later stop, so the budget is the fuel above the reserve.
    #[test]
    fn the_budget_of_the_last_lap_is_the_fuel_in_the_car() {
        let mut state = Scenario::MidRace.build();
        put_car(&mut state, 40, 0.5, 1.8);

        let budget = compute_max_sustainable(&state, 2.5, None, CAP, MARGIN).unwrap();
        assert!((budget.fuel_per_lap - 2.6).abs() < 0.001, "{budget:?}");
        assert!(!budget.unconstrained);
    }

    #[test]
    fn outcomes_are_ordered_by_consumption() {
        let state = Scenario::MidRace.build();
        let a = analyze(&state, MARGIN, CAP);
        assert!(!a.outcomes.is_empty());
        for w in a.outcomes.windows(2) {
            assert!(
                w[0].fuel_per_lap <= w[1].fuel_per_lap,
                "{} > {}",
                w[0].label,
                w[1].label,
            );
        }
    }

    /// Makes the race `extra_laps` longer, drives `laps` more laps at exactly the reference rate,
    /// and returns the stop count and the budget of each frame.
    fn drive_at_reference(
        scenario: Scenario,
        extra_laps: i32,
        laps: i32,
    ) -> Vec<(i32, MaxSustainableRate)> {
        const FRAMES_PER_LAP: i32 = 100;
        let mut state = scenario.build();
        if scenario != Scenario::Timed {
            state.latest_frame.session_laps_total += extra_laps;
        }
        state.latest_frame.session_laps_remain_ex += extra_laps;
        let rates = Rates::from_state(&state, state.get_effective_total_laps());
        let reference = rates.reference().unwrap();
        let first = state.latest_frame.clone();
        let mut frames = Vec::new();
        for frame in 0..laps * FRAMES_PER_LAP {
            let driven = frame as f32 / FRAMES_PER_LAP as f32;
            let position = first.lap_dist_pct + driven;
            let new_laps = position.floor() as i32;
            let now = &mut state.latest_frame;
            now.lap_dist_pct = position.fract();
            now.lap_current = first.lap_current + new_laps;
            now.leader_lap = first.leader_lap + new_laps;
            now.session_laps_remain_ex = first.session_laps_remain_ex - new_laps;
            now.fuel_level = first.fuel_level - driven * reference;
            if now.lap_current != state.current_lap {
                state.plan_start = PlanStart {
                    fuel_level: now.fuel_level,
                    lap_position: (now.lap_current - 1) as f32,
                };
            }
            state.current_lap = now.lap_current;
            let budget =
                compute_max_sustainable(&state, reference, rates.push, CAP, MARGIN).unwrap();
            frames.push((stops_at(&state, reference, CAP).unwrap(), budget));
        }
        frames
    }

    #[test]
    fn a_steady_pace_does_not_change_the_plan() {
        for scenario in [Scenario::MidRace, Scenario::Yellow, Scenario::Timed] {
            for extra_laps in 0..60 {
                let frames = drive_at_reference(scenario, extra_laps, 3);
                // The limit of the rate can move slowly, because the car drives below it. Thus it can
                // go above the drivable rate, but it does not come back.
                for pair in frames.windows(2) {
                    let [(stops_before, before), (stops_after, after)] = pair else {
                        unreachable!("windows(2) gives pairs")
                    };
                    assert!(
                        stops_before == stops_after
                            && (after.unconstrained || !before.unconstrained)
                            && (before.fuel_per_lap - after.fuel_per_lap).abs() < 0.005,
                        "{scenario:?} + {extra_laps} laps: {pair:?}"
                    );
                }
            }
        }
    }

    /// The car uses more fuel in the first half of the lap than in the second half.
    #[test]
    fn uneven_fuel_use_in_a_lap_does_not_change_the_label() {
        for fuel_level in (300..600).step_by(3).map(|tenths| tenths as f32 / 10.0) {
            let mut state = Scenario::MidRace.build();
            put_car(&mut state, 12, 0.0, fuel_level);
            let budget = |state: &AppState| {
                compute_max_sustainable(state, 2.5, Some(2.6), CAP, MARGIN).unwrap()
            };
            let at_the_line = budget(&state);
            for step in 1..100 {
                let progress = step as f32 / 100.0;
                let used = 2.5 * progress + 0.3 * (core::f32::consts::PI * progress).sin();
                state.latest_frame.lap_dist_pct = progress;
                state.latest_frame.fuel_level = fuel_level - used;
                let now = budget(&state);
                assert_eq!(
                    now.unconstrained, at_the_line.unconstrained,
                    "{fuel_level} L at {progress}"
                );
                assert!(now.fuel_per_lap <= at_the_line.fuel_per_lap);
            }
        }
    }

    #[test]
    fn drivable_rate_uses_push_only_above_the_reference() {
        let fallback = 2.0 * (1.0 + MAX_REPORTABLE_HEADROOM_FRAC);

        assert_eq!(drivable_rate(2.0, Some(2.1)), 2.1);
        assert_eq!(drivable_rate(2.0, Some(2.0)), fallback);
        assert_eq!(drivable_rate(2.0, None), fallback);
    }

    #[test]
    fn the_window_has_exactly_the_laps_that_add_no_stop() {
        check!()
            .with_generator((
                1i32..100,
                1i32..100,
                floats(0.0f32, 0.999),
                floats(0.0f32, 1.0),
                floats(20.0f32, 120.0),
                floats(0.0f32, 5.0),
                floats(0.5f32, 8.0),
            ))
            .cloned()
            .for_each(
                |(
                    current_lap,
                    laps_after,
                    lap_dist_pct,
                    fuel_fraction,
                    capacity,
                    reserve,
                    rate,
                )| {
                    let total_laps = current_lap + laps_after;
                    let mut state = Scenario::MidRace.build();
                    state.latest_frame.session_laps_total = total_laps;
                    put_car(
                        &mut state,
                        current_lap,
                        lap_dist_pct,
                        fuel_fraction * capacity,
                    );
                    let plan = simulate_plan(&state, rate, capacity, reserve);
                    if !plan.can_finish || plan.num_stops == 0 {
                        return;
                    }

                    let fuel_after_lap = f64::from(state.fuel_after_lap(rate));
                    let usable = f64::from(capacity - reserve);
                    let laps_at = |rate: f64| -> Vec<i32> {
                        let laps_per_tank = (usable / rate) as i32;
                        (current_lap..total_laps)
                            .filter(|lap| {
                                *lap == current_lap
                                    || f64::from(lap - current_lap) * rate <= fuel_after_lap
                            })
                            .filter(|lap| total_laps - lap <= plan.num_stops * laps_per_tank)
                            .collect()
                    };
                    let laps = laps_at(f64::from(rate));
                    // Near the edge of a step, a rounding error can change the result.
                    if laps != laps_at(f64::from(rate) * 1.0001) {
                        return;
                    }
                    if laps != laps_at(f64::from(rate) * 0.9999) {
                        return;
                    }

                    let window = compute_pit_window(&state, rate, capacity, reserve).unwrap();
                    assert_eq!(
                        (window.earliest_lap..=window.latest_lap).collect::<Vec<_>>(),
                        laps
                    );
                },
            );
    }

    #[test]
    fn the_budget_keeps_the_stop_count() {
        check!()
            .with_generator((
                1i32..100,
                0i32..100,
                floats(0.0f32, 0.999),
                floats(0.0f32, 1.0),
                floats(20.0f32, 120.0),
                floats(0.0f32, 5.0),
                floats(0.5f32, 8.0),
                one_of((constant(None), floats(0.9f32, 1.5).map_gen(Some))),
            ))
            .cloned()
            .for_each(
                |(
                    current_lap,
                    laps_after,
                    lap_dist_pct,
                    fuel_fraction,
                    capacity,
                    reserve,
                    rate,
                    push_ratio,
                )| {
                    let mut state = Scenario::MidRace.build();
                    state.latest_frame.session_laps_total = current_lap + laps_after;
                    put_car(
                        &mut state,
                        current_lap,
                        lap_dist_pct,
                        fuel_fraction * capacity,
                    );
                    let push = push_ratio.map(|ratio| ratio * rate);

                    if let Some(budget) =
                        compute_max_sustainable(&state, rate, push, capacity, reserve)
                    {
                        let plan = simulate_plan(&state, rate, capacity, reserve);
                        let at_budget =
                            simulate_plan(&state, budget.fuel_per_lap, capacity, reserve);
                        assert!(at_budget.can_finish);
                        assert!(at_budget.num_stops <= plan.num_stops);
                        assert!(budget.fuel_per_lap <= drivable_rate(rate, push));
                    }
                },
            );
    }

    #[test]
    fn rates_are_ordered() {
        check!()
            .with_generator((
                produce::<Vec<(f32, bool, bool)>>()
                    .with()
                    .len(0usize..60)
                    .values((
                        floats(0.5f32, 6.0),
                        produce::<bool>().with().weight(0.1),
                        produce::<bool>().with().weight(0.1),
                    )),
                1i32..300,
            ))
            .cloned()
            .for_each(|(laps, total_laps)| {
                let mut state = AppState::new();
                state.latest_frame.session_laps_total = total_laps;
                state.lap_data = (1..)
                    .zip(laps)
                    .map(
                        |(lap_number, (fuel_used, is_yellow, had_pit_activity))| LapData {
                            lap_number,
                            fuel_used,
                            green_flag_count: 1,
                            yellow_flag_count: u64::from(is_yellow),
                            had_pit_activity,
                        },
                    )
                    .collect();
                let rates = Rates::from_state(&state, total_laps);
                let known: Vec<f32> = [rates.low, rates.avg, rates.push, rates.max]
                    .into_iter()
                    .flatten()
                    .collect();

                assert!(known.is_empty() || known.len() == 4);
                assert!(
                    known.windows(2).all(|pair| pair[0] <= pair[1] * 1.00001),
                    "{:?}",
                    known
                );
            });
    }
}
