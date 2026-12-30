// Only Windows has the shared memory of iRacing. The other targets compile the code that reads it for
// the unit tests only.
#[cfg_attr(not(windows), allow(dead_code))]
mod frame;
mod fuel_limit;
pub mod ibt;
#[cfg_attr(not(windows), allow(dead_code))]
mod irsdk;
pub mod ride_height;
#[cfg(windows)]
mod sender;
#[cfg_attr(not(windows), allow(dead_code))]
mod session_info;
#[cfg(windows)]
mod shared_memory;

pub use fuel_limit::{fuel_capacity, session_max_fuel_ltr};
#[cfg(windows)]
pub use sender::run_sender_loop;

/// Stub for platforms other than Windows. It does nothing.
#[cfg(not(windows))]
pub async fn run_sender_loop(
    _sender_state: std::sync::Arc<std::sync::Mutex<checking_fuel::SenderState>>,
) {
    core::future::pending().await
}
