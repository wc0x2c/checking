//! Puts problems on the Errors page and in the log.

use std::sync::Mutex;

use checking_fuel::{AppState, ParseError};

/// Records a problem. A problem that occurs again replaces the earlier one, so a loop that tries
/// again does not push the other problems off the page.
pub fn report(state: &Mutex<AppState>, error: ParseError) {
    let mut state = state.lock().unwrap();
    let is_same = |old: &ParseError| old.source == error.source && old.message == error.message;
    let count_before = state.parse_errors.len();
    state.parse_errors.retain(|old| !is_same(old));
    if state.parse_errors.len() == count_before {
        log::warn!("{}: {}", error.source, error.message);
    }
    state.add_parse_error(error);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_problem_is_on_the_page_one_time() {
        let state = Mutex::new(AppState::new());
        for (source, message) in [("A", "x"), ("B", "x"), ("A", "y"), ("A", "x")] {
            report(&state, ParseError::new(source, "IO", message.to_owned()));
        }
        let state = state.lock().unwrap();
        let problems: Vec<_> = state
            .parse_errors
            .iter()
            .map(|e| (e.source.as_str(), e.message.as_str()))
            .collect();
        assert_eq!(problems, [("B", "x"), ("A", "y"), ("A", "x")]);
    }
}
