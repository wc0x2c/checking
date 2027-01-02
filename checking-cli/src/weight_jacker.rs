//! Weight jacker buttons: one press of a wheel button sends an arrow key a set number of times.
//!
//! In iRacing, each arrow key press moves the weight jacker one step. A large change takes many key
//! presses, which the driver cannot do at speed. This module does what a Pulover Macro Creator
//! macro did before: it reads the joystick buttons, and on each new press it sends the key.
//!
//! The buttons are read also while the keys of an earlier press are sent. Thus a fast double press
//! gives two times the key presses, and the second press does not get lost.
//!
//! The joystick numbers are the same as in AutoHotkey and Pulover, thus `2Joy8` is joystick 2,
//! button 8.
//!
//! Windows gives the keys to the window that has the focus. The keys must not go to a different
//! program, such as a chat, so the module sends them only while iRacing has the focus.

use core::time::Duration;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Highest button number that the Windows joystick API reports.
pub const MAX_BUTTON: u32 = 32;

/// Highest joystick number that the Windows joystick API reports.
pub const MAX_JOYSTICK: u32 = 16;

/// Time between two reads of the buttons. A button press on a wheel is longer than 50 ms, so this
/// does not miss a press.
const POLL_PERIOD: Duration = Duration::from_millis(10);

/// Time between two checks of the settings when the function is off.
const DISABLED_PERIOD: Duration = Duration::from_millis(250);

/// Time between two reads of a joystick that is not connected. Windows looks for the device again on
/// each of these reads, which is slow.
const DISCONNECTED_PERIOD: Duration = Duration::from_millis(250);

/// The weight jacker of the Dallara IR18 has 40 steps, from -20 to 20. A larger number in the config
/// file has no more effect, and could use all the memory.
const MAX_PRESSES: u32 = 40;

/// A larger delay in the config file would block the key presses for up to 49 days.
const MAX_DELAY_MS: u32 = 1000;

/// The longest time to hold a key down. A game could repeat a key that is down for a long time.
const MAX_HOLD: Duration = Duration::from_millis(50);

/// The number of times to try a key press that Windows refuses.
const MAX_TRIES: u32 = 5;

/// Settings of the weight jacker buttons. The defaults are the values of the Pulover macro that this
/// function replaces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeightJackerConfig {
    pub enabled: bool,
    /// Joystick number, from 1. Windows numbers the joysticks in the order that they connect.
    pub joystick: u32,
    /// Button number, from 1, that sends the up arrow key.
    pub up_button: u32,
    /// Button number, from 1, that sends the down arrow key.
    pub down_button: u32,
    /// Number of key presses for one button press.
    pub presses: u32,
    /// Time in milliseconds between two key presses.
    pub delay_ms: u32,
}

impl Default for WeightJackerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            joystick: 2,
            up_button: 8,
            down_button: 3,
            presses: 5,
            delay_ms: 50,
        }
    }
}

/// The arrow key to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

impl Direction {
    /// The keyboard scan code of the arrow key. iRacing reads the keyboard with DirectInput, which
    /// sees scan codes and not virtual keys. The arrow keys are extended keys.
    pub fn scan_code(self) -> u16 {
        match self {
            Self::Up => 0x48,
            Self::Down => 0x50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ButtonState {
    /// The button was not read yet, so a pressed button is possibly held for a long time.
    #[default]
    Unknown,
    Released,
    Pressed,
}

impl ButtonState {
    /// Reads one button from the button mask, in which bit 0 is button 1. A button number outside
    /// 1 to `MAX_BUTTON` is always released.
    fn from_mask(mask: u32, button: u32) -> Self {
        let bit = button
            .checked_sub(1)
            .and_then(|shift| 1u32.checked_shl(shift));
        match bit {
            Some(bit) if mask & bit != 0 => Self::Pressed,
            _ => Self::Released,
        }
    }
}

/// Finds the new presses of the up and down buttons. A held button gives one press only.
#[derive(Debug, Default)]
pub struct PressDetector {
    up: ButtonState,
    down: ButtonState,
}

impl PressDetector {
    /// Returns the direction of each button that changed from released to pressed since the last
    /// call.
    pub fn update(
        &mut self,
        buttons: u32,
        config: &WeightJackerConfig,
    ) -> impl Iterator<Item = Direction> + use<> {
        let up = Self::is_new_press(&mut self.up, buttons, config.up_button);
        let down = Self::is_new_press(&mut self.down, buttons, config.down_button);
        [up.then_some(Direction::Up), down.then_some(Direction::Down)]
            .into_iter()
            .flatten()
    }

    fn is_new_press(state: &mut ButtonState, buttons: u32, button: u32) -> bool {
        let new_state = ButtonState::from_mask(buttons, button);
        let is_new_press = *state == ButtonState::Released && new_state == ButtonState::Pressed;
        *state = new_state;
        is_new_press
    }
}

/// Reads the buttons of a joystick.
pub trait Joystick {
    /// Returns the button mask of the joystick, in which bit 0 is button 1, or `None` when the
    /// joystick is not connected.
    fn buttons(&mut self, joystick: u32) -> Option<u32>;
}

/// Sends key presses.
pub trait Keyboard {
    /// Tells if iRacing has the focus, so that it gets the key presses.
    fn is_game_focused(&mut self) -> bool;

    /// Sends a press or a release of the arrow key. Returns false if the system refused it.
    fn send(&mut self, direction: Direction, action: KeyAction) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    Release,
}

/// Reads the buttons and sends the keys. `sleep` waits for a duration; the tests give a function
/// that only records the duration.
pub struct Worker<J, K, S> {
    joystick: J,
    keyboard: K,
    sleep: S,
    detector: PressDetector,
    /// The settings of the last poll.
    config_before: WeightJackerConfig,
    /// The key presses that wait to be sent, in the order of the button presses.
    queue: VecDeque<Direction>,
    /// The key that is down.
    key_down: Option<Direction>,
    /// The number of times that the system refused the next key press.
    refused_tries: u32,
    /// Time until the next press or release can be sent. Only `sleep` lets time go by, because a
    /// read and a key press take almost no time. Thus the worker counts this time down with each
    /// sleep.
    wait: Duration,
}

impl<J: Joystick, K: Keyboard, S: FnMut(Duration)> Worker<J, K, S> {
    pub fn new(joystick: J, keyboard: K, sleep: S) -> Self {
        Self {
            joystick,
            keyboard,
            sleep,
            detector: PressDetector::default(),
            config_before: WeightJackerConfig::default(),
            queue: VecDeque::new(),
            key_down: None,
            refused_tries: 0,
            wait: Duration::ZERO,
        }
    }

    /// Reads the buttons one time, adds the key presses of each new press to the queue, sends the
    /// key presses that are due, and then waits until the next read. Drops the queue when iRacing
    /// does not have the focus, because a late change of the weight jacker would surprise the driver.
    pub fn poll(&mut self, config: &WeightJackerConfig) {
        if !config.enabled {
            // Forget the buttons and the queue, so that nothing is sent after the function goes
            // off, and a button held when the function goes on is not a press.
            self.detector = PressDetector::default();
            self.queue.clear();
            self.refused_tries = 0;
            self.wait = Duration::ZERO;
            self.release_key();
            (self.sleep)(DISABLED_PERIOD);
            return;
        }

        // A button that is held while the user selects its number in the settings is not a press.
        let buttons_of = |c: &WeightJackerConfig| (c.joystick, c.up_button, c.down_button);
        if buttons_of(config) != buttons_of(&self.config_before) {
            self.detector = PressDetector::default();
        }
        self.config_before = *config;

        // A disconnected joystick has no pressed buttons. Thus a button held while the joystick
        // connects again counts as a new press.
        let buttons = self.joystick.buttons(config.joystick);
        let presses = config.presses.min(MAX_PRESSES) as usize;
        for direction in self.detector.update(buttons.unwrap_or(0), config) {
            self.queue.extend(core::iter::repeat_n(direction, presses));
        }
        if !self.queue.is_empty() && !self.keyboard.is_game_focused() {
            log::warn!(
                "Dropped {} weight jacker key presses, because iRacing does not have the focus. \
                 Click the iRacing window, and then push the button again.",
                self.queue.len()
            );
            self.queue.clear();
            self.refused_tries = 0;
        }

        let delay = Duration::from_millis(config.delay_ms.min(MAX_DELAY_MS).into());
        // A game that reads the keyboard one time in each frame does not see a shorter press.
        let hold = (delay / 2).min(MAX_HOLD);
        while self.wait.is_zero() && (self.key_down.is_some() || !self.queue.is_empty()) {
            self.wait = if self.key_down.is_some() {
                if self.release_key() {
                    delay - hold
                } else {
                    POLL_PERIOD
                }
            } else if self.press_next_key() {
                hold
            } else {
                POLL_PERIOD
            };
        }

        // Wake up when the next press or release is due, if that is before the next read.
        let period = if self.key_down.is_some() || !self.queue.is_empty() {
            self.wait.min(POLL_PERIOD)
        } else if buttons.is_none() {
            DISCONNECTED_PERIOD
        } else {
            POLL_PERIOD
        };
        (self.sleep)(period);
        self.wait = self.wait.saturating_sub(period);
    }

    /// Releases the key that is down. Returns false if the system refused it, and then the key is
    /// still down.
    fn release_key(&mut self) -> bool {
        let Some(direction) = self.key_down else {
            return true;
        };
        let is_sent = self.keyboard.send(direction, KeyAction::Release);
        if is_sent {
            self.key_down = None;
        }
        is_sent
    }

    /// Presses the first key of the queue. Returns false if the system refused it. The key stays in
    /// the queue for the next try, up to `MAX_TRIES`.
    fn press_next_key(&mut self) -> bool {
        let Some(&direction) = self.queue.front() else {
            return false;
        };
        let is_sent = self.keyboard.send(direction, KeyAction::Press);
        if is_sent {
            self.key_down = Some(direction);
        } else {
            self.refused_tries += 1;
        }
        if is_sent || self.refused_tries == MAX_TRIES {
            self.queue.pop_front();
            if self.refused_tries > 0 {
                log::warn!(
                    "Windows refused a weight jacker key press {} times, and the key press was {}. \
                     If this occurs often, close other programs that send keys.",
                    self.refused_tries,
                    if is_sent { "then sent" } else { "dropped" },
                );
            }
            self.refused_tries = 0;
        }
        is_sent
    }
}

/// Tells if a window with this class and title is the iRacing simulator. The launcher and the web
/// pages of iRacing are different programs, and must not match.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_game_window(class: &str, title: &str) -> bool {
    class == "SimWinClass" || title == "iRacing.com Simulator"
}

/// Starts the worker on its own thread. The worker reads `config` before each poll, so a change in
/// the settings applies at once.
#[cfg(windows)]
pub fn spawn(config: std::sync::Arc<std::sync::Mutex<WeightJackerConfig>>) {
    std::thread::spawn(move || {
        let mut worker = Worker::new(
            windows_input::WinmmJoystick,
            windows_input::ScanCodeKeyboard,
            std::thread::sleep,
        );
        loop {
            let current = *config.lock().unwrap();
            worker.poll(&current);
        }
    });
}

#[cfg(windows)]
mod windows_input {
    use super::{Direction, Joystick, KeyAction, Keyboard, is_game_window};
    use core::mem::size_of;
    use windows::Win32::Media::Multimedia::{
        JOY_RETURNBUTTONS, JOYERR_NOERROR, JOYINFOEX, joyGetPosEx,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput, VIRTUAL_KEY,
    };

    /// Reads the joystick with the winmm API, which has the same joystick numbers as AutoHotkey.
    pub struct WinmmJoystick;

    impl Joystick for WinmmJoystick {
        fn buttons(&mut self, joystick: u32) -> Option<u32> {
            // winmm numbers the joysticks from 0.
            let id = joystick.checked_sub(1)?;
            let mut info = JOYINFOEX {
                dwSize: size_of::<JOYINFOEX>() as u32,
                dwFlags: JOY_RETURNBUTTONS as u32,
                ..Default::default()
            };
            // SAFETY: `info` is a valid JOYINFOEX with the correct `dwSize`.
            let result = unsafe { joyGetPosEx(id, &mut info) };
            (result == JOYERR_NOERROR).then_some(info.dwButtons)
        }
    }

    // The `windows` crate has these functions only with its feature Win32_UI_WindowsAndMessaging.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetClassNameW(window: isize, text: *mut u16, capacity: i32) -> i32;
        fn GetWindowTextW(window: isize, text: *mut u16, capacity: i32) -> i32;
    }

    /// Sends the keys as scan codes, because iRacing does not see virtual keys.
    pub struct ScanCodeKeyboard;

    impl Keyboard for ScanCodeKeyboard {
        fn is_game_focused(&mut self) -> bool {
            // SAFETY: The function has no conditions.
            let window = unsafe { GetForegroundWindow() };
            let mut class = [0; 64];
            // SAFETY: `class` has space for the given number of characters. A window handle that is
            // not valid gives an error.
            let class_length = unsafe { GetClassNameW(window, class.as_mut_ptr(), 64) };
            let mut title = [0; 64];
            // SAFETY: The same as for `GetClassNameW`.
            let title_length = unsafe { GetWindowTextW(window, title.as_mut_ptr(), 64) };
            let text = |characters: &[u16], length: i32| {
                String::from_utf16_lossy(&characters[..usize::try_from(length).unwrap_or(0)])
            };
            is_game_window(&text(&class, class_length), &text(&title, title_length))
        }

        fn send(&mut self, direction: Direction, action: KeyAction) -> bool {
            let action_flag = match action {
                KeyAction::Press => KEYBD_EVENT_FLAGS(0),
                KeyAction::Release => KEYEVENTF_KEYUP,
            };
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: direction.scan_code(),
                        dwFlags: KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY | action_flag,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            // SAFETY: The input is a plain keyboard event, and `cbsize` is the size of INPUT.
            let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
            sent == 1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use bolero::{check, generator::*};

    use super::*;

    const UP_MASK: u32 = 1 << 7; // Button 8.
    const DOWN_MASK: u32 = 1 << 2; // Button 3.

    fn enabled() -> WeightJackerConfig {
        WeightJackerConfig {
            enabled: true,
            ..WeightJackerConfig::default()
        }
    }

    /// One event that the fake devices record, in order.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Event {
        Key(Direction, KeyAction),
        Sleep(Duration),
    }

    /// A joystick that gives the button masks of a list, one for each read. `None` is a
    /// disconnected joystick.
    struct FakeJoystick {
        reads: std::vec::IntoIter<Option<u32>>,
        joysticks_read: Vec<u32>,
    }

    impl Joystick for FakeJoystick {
        fn buttons(&mut self, joystick: u32) -> Option<u32> {
            self.joysticks_read.push(joystick);
            self.reads.next().flatten()
        }
    }

    /// Records the key presses. The game has the focus for the first `focused_checks` checks.
    struct FakeKeyboard<'a> {
        events: &'a RefCell<Vec<Event>>,
        focused_checks: usize,
        /// The number of events that the system refuses before it accepts the others.
        refusals: usize,
    }

    impl Keyboard for FakeKeyboard<'_> {
        fn is_game_focused(&mut self) -> bool {
            let is_focused = self.focused_checks > 0;
            self.focused_checks = self.focused_checks.saturating_sub(1);
            is_focused
        }

        fn send(&mut self, direction: Direction, action: KeyAction) -> bool {
            if self.refusals > 0 {
                self.refusals -= 1;
                return false;
            }
            self.events.borrow_mut().push(Event::Key(direction, action));
            true
        }
    }

    /// Polls one time with each config. The joystick gives one mask of `reads` to each poll that
    /// reads it, and is then disconnected.
    fn run_configs(
        configs: &[WeightJackerConfig],
        reads: Vec<Option<u32>>,
        focused_checks: usize,
    ) -> Vec<Event> {
        let events = RefCell::new(Vec::new());
        let joystick = FakeJoystick {
            reads: reads.into_iter(),
            joysticks_read: Vec::new(),
        };
        let keyboard = FakeKeyboard {
            events: &events,
            focused_checks,
            refusals: 0,
        };
        let mut worker = Worker::new(joystick, keyboard, |duration| {
            events.borrow_mut().push(Event::Sleep(duration));
        });
        for config in configs {
            worker.poll(config);
        }
        drop(worker);
        events.into_inner()
    }

    /// Reads released buttons one time, then polls `polls` times, and returns the events and the joysticks that were read. The joystick
    /// gives the masks of `reads` in sequence. After them, it is disconnected, thus the extra polls
    /// send the key presses that are still in the queue.
    fn run(
        config: &WeightJackerConfig,
        reads: Vec<Option<u32>>,
        polls: usize,
    ) -> (Vec<Event>, Vec<u32>) {
        run_with_refusals(config, reads, polls, 0)
    }

    fn run_with_refusals(
        config: &WeightJackerConfig,
        reads: Vec<Option<u32>>,
        polls: usize,
        refusals: usize,
    ) -> (Vec<Event>, Vec<u32>) {
        let events = RefCell::new(Vec::new());
        let joystick = FakeJoystick {
            reads: [vec![Some(0)], reads].concat().into_iter(),
            joysticks_read: Vec::new(),
        };
        let keyboard = FakeKeyboard {
            events: &events,
            focused_checks: usize::MAX,
            refusals,
        };
        let mut worker = Worker::new(joystick, keyboard, |duration| {
            events.borrow_mut().push(Event::Sleep(duration));
        });
        worker.poll(config);
        events.borrow_mut().clear();
        for _ in 0..polls {
            worker.poll(config);
        }
        let joysticks_read = worker.joystick.joysticks_read.clone();
        drop(worker);
        (events.into_inner(), joysticks_read)
    }

    fn taps(events: &[Event]) -> Vec<Direction> {
        tap_times(events).into_iter().map(|(_, d)| d).collect()
    }

    /// The time of each key press from the start, from the sum of the sleeps before it.
    fn tap_times(events: &[Event]) -> Vec<(Duration, Direction)> {
        let mut now = Duration::ZERO;
        events
            .iter()
            .filter_map(|e| match e {
                Event::Key(d, KeyAction::Press) => Some((now, *d)),
                Event::Key(_, KeyAction::Release) => None,
                Event::Sleep(duration) => {
                    now += *duration;
                    None
                }
            })
            .collect()
    }

    /// The number of key presses that a game sees if it reads the keyboard one time in each frame.
    fn presses_seen_by_game(events: &[Event], first_frame: Duration, frame: Duration) -> usize {
        let mut now = Duration::ZERO;
        let mut next_frame = first_frame;
        let mut is_down = false;
        let mut was_down = false;
        let mut presses = 0;
        for event in events {
            match event {
                Event::Key(_, action) => is_down = *action == KeyAction::Press,
                Event::Sleep(duration) => {
                    now += *duration;
                    while next_frame < now {
                        presses += usize::from(is_down && !was_down);
                        was_down = is_down;
                        next_frame += frame;
                    }
                }
            }
        }
        presses
    }

    fn ms(values: &[u64]) -> Vec<Duration> {
        values.iter().map(|v| Duration::from_millis(*v)).collect()
    }

    /// Enough polls to send all key presses of `button_presses` presses with the default delay.
    const fn drain_polls(button_presses: usize) -> usize {
        button_presses * 5 * 6 + 1
    }

    #[test]
    fn defaults_are_the_values_of_the_pulover_macro() {
        let config = WeightJackerConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.joystick, 2);
        assert_eq!(config.up_button, 8);
        assert_eq!(config.down_button, 3);
        assert_eq!(config.presses, 5);
        assert_eq!(config.delay_ms, 50);
    }

    #[test]
    fn button_numbers_start_at_one() {
        assert_eq!(ButtonState::from_mask(0b1, 1), ButtonState::Pressed);
        assert_eq!(ButtonState::from_mask(0b1, 2), ButtonState::Released);
        assert_eq!(ButtonState::from_mask(1 << 31, 32), ButtonState::Pressed);
    }

    #[test]
    fn button_numbers_outside_the_range_are_never_pressed() {
        assert_eq!(ButtonState::from_mask(u32::MAX, 0), ButtonState::Released);
        assert_eq!(
            ButtonState::from_mask(u32::MAX, MAX_BUTTON + 1),
            ButtonState::Released
        );
        assert_eq!(
            ButtonState::from_mask(u32::MAX, u32::MAX),
            ButtonState::Released
        );
    }

    #[test]
    fn a_held_button_gives_one_press() {
        let config = enabled();
        let mut detector = PressDetector::default();
        assert_eq!(detector.update(0, &config).count(), 0);

        assert_eq!(
            detector.update(UP_MASK, &config).collect::<Vec<_>>(),
            [Direction::Up]
        );
        assert_eq!(detector.update(UP_MASK, &config).count(), 0);
        assert_eq!(detector.update(0, &config).count(), 0);
        assert_eq!(
            detector.update(UP_MASK, &config).collect::<Vec<_>>(),
            [Direction::Up]
        );
    }

    #[test]
    fn both_buttons_at_the_same_time_give_both_presses() {
        let config = enabled();
        let mut detector = PressDetector::default();
        assert_eq!(detector.update(0, &config).count(), 0);

        assert_eq!(
            detector
                .update(UP_MASK | DOWN_MASK, &config)
                .collect::<Vec<_>>(),
            [Direction::Up, Direction::Down]
        );
    }

    #[test]
    fn other_buttons_give_no_press() {
        let config = enabled();
        let mut detector = PressDetector::default();
        assert_eq!(detector.update(0, &config).count(), 0);

        assert_eq!(detector.update(!(UP_MASK | DOWN_MASK), &config).count(), 0);
    }

    #[test]
    fn one_press_sends_the_key_with_the_delay_between_presses() {
        let (events, joysticks_read) = run(&enabled(), vec![Some(UP_MASK)], drain_polls(1));

        assert_eq!(
            tap_times(&events),
            ms(&[0, 50, 100, 150, 200])
                .into_iter()
                .map(|t| (t, Direction::Up))
                .collect::<Vec<_>>()
        );
        assert!(joysticks_read.iter().all(|j| *j == 2));
    }

    /// The second press comes while the key presses of the first are still sent. It must add its
    /// own key presses, at the same delay, after the first ones.
    #[test]
    fn a_fast_double_press_sends_both_counts() {
        let reads = vec![Some(UP_MASK), Some(0), Some(UP_MASK)];
        let (events, _) = run(&enabled(), reads, drain_polls(2));

        let times: Vec<Duration> = tap_times(&events).into_iter().map(|(t, _)| t).collect();
        assert_eq!(times, ms(&[0, 50, 100, 150, 200, 250, 300, 350, 400, 450]));
        assert_eq!(taps(&events), [Direction::Up; 10]);
    }

    #[test]
    fn presses_in_both_directions_keep_their_order() {
        let reads = vec![Some(UP_MASK), Some(DOWN_MASK)];
        let (events, _) = run(&enabled(), reads, drain_polls(2));

        let mut expected = vec![Direction::Up; 5];
        expected.extend([Direction::Down; 5]);
        assert_eq!(taps(&events), expected);
    }

    #[test]
    fn the_down_button_sends_the_down_key() {
        let (events, _) = run(&enabled(), vec![Some(DOWN_MASK)], drain_polls(1));
        assert_eq!(taps(&events), [Direction::Down; 5]);
    }

    #[test]
    fn zero_delay_sends_all_key_presses_at_once() {
        let config = WeightJackerConfig {
            delay_ms: 0,
            ..enabled()
        };
        let (events, _) = run(&config, vec![Some(UP_MASK)], 1);

        let tap = [KeyAction::Press, KeyAction::Release].map(|a| Event::Key(Direction::Up, a));
        let mut expected = tap.repeat(5);
        expected.push(Event::Sleep(POLL_PERIOD));
        assert_eq!(events, expected);
    }

    #[test]
    fn nothing_is_sent_when_the_function_is_off() {
        let (events, joysticks_read) = run(
            &WeightJackerConfig::default(),
            vec![Some(UP_MASK), Some(0), Some(UP_MASK)],
            3,
        );

        assert!(taps(&events).is_empty());
        assert!(joysticks_read.is_empty());
        assert_eq!(events, [Event::Sleep(DISABLED_PERIOD); 3]);
    }

    #[test]
    fn turning_the_function_off_drops_the_queued_key_presses() {
        let mut configs = vec![enabled(); 2];
        configs.push(WeightJackerConfig::default());
        configs.extend([enabled(); drain_polls(1)]);
        let events = run_configs(&configs, vec![Some(0), Some(UP_MASK)], usize::MAX);
        assert_eq!(taps(&events), [Direction::Up]);
        assert_eq!(
            events[1..3],
            [
                Event::Key(Direction::Up, KeyAction::Press),
                Event::Sleep(POLL_PERIOD)
            ]
        );
        assert_eq!(events[3], Event::Key(Direction::Up, KeyAction::Release));
    }

    #[test]
    fn a_game_that_reads_once_per_frame_sees_each_press() {
        check!()
            .with_generator((1usize..8, 0u64..20_000, 5_000u64..=25_000))
            .cloned()
            .for_each(|(button_presses, first_frame_us, frame_us)| {
                let reads = [Some(UP_MASK), Some(0)].repeat(button_presses);
                let (events, _) = run(&enabled(), reads, drain_polls(button_presses));
                let seen = presses_seen_by_game(
                    &events,
                    Duration::from_micros(first_frame_us),
                    Duration::from_micros(frame_us),
                );
                assert_eq!(seen, button_presses * 5);
            });
    }

    #[test]
    fn a_long_delay_does_not_hold_the_key_for_longer() {
        let config = WeightJackerConfig {
            presses: 1,
            delay_ms: 1000,
            ..enabled()
        };
        let (events, _) = run(&config, vec![Some(UP_MASK)], 10);
        let release = Event::Key(Direction::Up, KeyAction::Release);
        let held: Duration = events
            .iter()
            .take_while(|event| **event != release)
            .filter_map(|event| match event {
                Event::Sleep(duration) => Some(*duration),
                Event::Key(..) => None,
            })
            .sum();

        assert!(events.contains(&release));
        assert_eq!(held, MAX_HOLD);
    }

    #[test]
    fn a_refused_key_press_is_sent_again() {
        let max_tries = MAX_TRIES as usize;
        for (refusals, presses) in [(0, 5), (1, 5), (max_tries - 1, 5), (max_tries, 4)] {
            let polls = drain_polls(1) + refusals;
            let (events, _) = run_with_refusals(&enabled(), vec![Some(UP_MASK)], polls, refusals);
            assert_eq!(taps(&events).len(), presses, "{refusals} refusals");
        }
    }

    #[test]
    fn a_refused_release_is_sent_again() {
        let keyboard_events = RefCell::new(Vec::new());
        let mut worker = Worker::new(
            FakeJoystick {
                reads: vec![].into_iter(),
                joysticks_read: Vec::new(),
            },
            FakeKeyboard {
                events: &keyboard_events,
                focused_checks: 0,
                refusals: 1,
            },
            |_| (),
        );
        worker.key_down = Some(Direction::Down);
        // The release does not need the focus, and it also occurs when the function is off.
        worker.poll(&WeightJackerConfig::default());
        assert_eq!(worker.key_down, Some(Direction::Down));
        worker.poll(&enabled());

        assert_eq!(worker.key_down, None);
        assert_eq!(
            *keyboard_events.borrow(),
            [Event::Key(Direction::Down, KeyAction::Release)]
        );
    }

    #[test]
    fn a_button_held_when_the_settings_change_is_not_a_press() {
        let other_button = WeightJackerConfig {
            up_button: 1,
            ..enabled()
        };
        for before in [WeightJackerConfig::default(), other_button] {
            let reads = vec![Some(UP_MASK); 4];
            let events = run_configs(&[before, enabled(), enabled()], reads, usize::MAX);
            assert_eq!(taps(&events), [], "{before:?}");
        }
    }

    #[test]
    fn keys_go_only_to_iracing() {
        let configs = [enabled(); drain_polls(1)];
        let reads = vec![Some(0), Some(UP_MASK)];
        assert_eq!(taps(&run_configs(&configs, reads.clone(), 0)), []);
        // Each key press takes 6 polls, so the game loses the focus after the second key press.
        assert_eq!(taps(&run_configs(&configs, reads, 7)), [Direction::Up; 2]);
    }

    #[test]
    fn only_the_simulator_is_the_game() {
        assert!(is_game_window("SimWinClass", ""));
        assert!(is_game_window("", "iRacing.com Simulator"));
        assert!(!is_game_window("Chrome_WidgetWin_1", "iRacing"));
        assert!(!is_game_window("", ""));
    }

    #[test]
    fn config_values_out_of_range_are_limited() {
        let config = WeightJackerConfig {
            presses: u32::MAX,
            delay_ms: u32::MAX,
            ..enabled()
        };
        let (events, _) = run(&config, vec![Some(UP_MASK)], 40 * 100 + 1);
        let times: Vec<_> = tap_times(&events)
            .into_iter()
            .map(|(time, _)| time)
            .collect();
        let expected: Vec<_> = (0..40).map(Duration::from_secs).collect();
        assert_eq!(times, expected);
    }

    #[test]
    fn a_disconnected_joystick_is_read_less_often() {
        let (events, _) = run(&enabled(), vec![None, Some(0)], 2);
        assert_eq!(
            events,
            [Event::Sleep(DISCONNECTED_PERIOD), Event::Sleep(POLL_PERIOD)]
        );
    }

    #[test]
    fn a_disconnected_joystick_releases_its_buttons() {
        let reads = vec![Some(UP_MASK), None, Some(UP_MASK)];
        let (events, _) = run(&enabled(), reads, drain_polls(2));
        assert_eq!(taps(&events), [Direction::Up; 10]);
    }

    #[test]
    fn zero_presses_sends_nothing() {
        let config = WeightJackerConfig {
            presses: 0,
            ..enabled()
        };
        let (events, _) = run(&config, vec![Some(UP_MASK)], 1);
        assert_eq!(events, [Event::Sleep(POLL_PERIOD)]);
    }

    #[test]
    fn config_without_the_key_loads_the_defaults() {
        let config: WeightJackerConfig = toml::from_str("enabled = true").unwrap();
        assert_eq!(config, enabled());
    }

    /// For each list of button masks, each direction gets `presses` key presses for each change
    /// of its button from released to pressed, also when the presses come faster than the keys
    /// are sent. Two key presses are never closer than the delay.
    #[test]
    fn all_key_presses_are_sent_at_the_delay() {
        check!()
            .with_generator((
                produce::<Vec<u32>>().with().len(0usize..64),
                0u32..8,
                0u32..100,
            ))
            .cloned()
            .for_each(|(masks, presses, delay_ms)| {
                let config = WeightJackerConfig {
                    presses,
                    delay_ms,
                    ..enabled()
                };
                let reads: Vec<_> = masks.iter().copied().map(Some).collect();
                // The press and the release wait for a maximum of delay_ms / 10 + 2 polls.
                let max_taps = 2 * masks.len() * presses as usize;
                let polls = masks.len() + max_taps * (delay_ms as usize / 10 + 2) + 1;
                let (events, _) = run(&config, reads, polls);

                let new_presses = |mask: u32| {
                    let mut previous = false;
                    masks
                        .iter()
                        .filter(|m| {
                            let now = *m & mask != 0;
                            let rising = now && !previous;
                            previous = now;
                            rising
                        })
                        .count() as u32
                };
                let sent = taps(&events);
                let ups = sent.iter().filter(|d| **d == Direction::Up).count() as u32;
                let downs = sent.iter().filter(|d| **d == Direction::Down).count() as u32;

                assert_eq!(ups, new_presses(UP_MASK) * presses);
                assert_eq!(downs, new_presses(DOWN_MASK) * presses);

                let delay = Duration::from_millis(u64::from(delay_ms));
                let times: Vec<Duration> = tap_times(&events).into_iter().map(|(t, _)| t).collect();
                for pair in times.windows(2) {
                    assert!(
                        pair[1] - pair[0] >= delay,
                        "{:?} then {:?}",
                        pair[0],
                        pair[1]
                    );
                }
            });
    }
}
