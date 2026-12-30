# checking-iracingio

Read iRacing telemetry in Rust. The [`checking`](https://github.com/wc0x2c/checking)
app uses this crate.

- `run_sender_loop` reads the shared memory of iRacing, and sends
  [`checking-protocol`](https://crates.io/crates/checking-protocol) frames over
  TCP. It works only on Windows. On other platforms, it does nothing.
- `ibt::Recording::read` reads an `.ibt` recording on all platforms. A recording
  without ride heights gives an error.
- `ride_height::LapRideHeight::all` finds the lowest ride height of each lap in a
  recording.
