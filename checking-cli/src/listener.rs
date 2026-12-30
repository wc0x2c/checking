//! Receives the telemetry frames from a sender on this PC or on a second PC.
//!
//! The port has no password, so the data can come from any program on the network. Only one sender
//! at a time can update the app. Two senders would mix the data of two cars.

use core::net::IpAddr;
use core::panic::AssertUnwindSafe;
use core::time::Duration;
use std::panic::catch_unwind;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use checking_fuel::{AppState, ParseError};
use checking_protocol::{MAX_FRAME_BYTES, TelemetryFrame, current_time_ms};
use futures::StreamExt;
use tokio::io::AsyncRead;
use tokio::net::TcpListener;
use tokio::time::{sleep, timeout};
use tokio_util::codec::{FramedRead, LengthDelimitedCodec};

use crate::report::report;

const BIND_RETRY: Duration = Duration::from_secs(3);
const ACCEPT_RETRY: Duration = Duration::from_secs(1);
/// If the active sender sends nothing for this time, the app shows that it is disconnected, and a
/// different sender can become active. A PC that loses power does not close its connection.
const SENDER_TIMEOUT: Duration = Duration::from_secs(5);
/// A connection that is not active closes after this time without data.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Listens on `address` and puts the telemetry in `state`. It does not return. If the port is in
/// use, it shows the problem on the Errors page and tries again.
pub async fn run(state: Arc<Mutex<AppState>>, address: String) {
    let receiver = Arc::new(Receiver::new(state));
    let listener = loop {
        match TcpListener::bind(&address).await {
            Ok(listener) => break listener,
            Err(e) => {
                receiver.report(
                    "IO",
                    format!(
                        "Cannot receive telemetry on {address}: {e}. Close the other copy of \
                         checking or the program that uses this port. The app tries again."
                    ),
                );
                sleep(BIND_RETRY).await;
            }
        }
    };

    let mut connection_id = 0;
    loop {
        match listener.accept().await {
            Ok((socket, peer)) => {
                let connection = Connection {
                    receiver: receiver.clone(),
                    id: connection_id,
                    peer: peer.ip(),
                };
                tokio::spawn(connection.serve(socket));
                connection_id += 1;
            }
            Err(e) => {
                receiver.report("IO", format!("Cannot accept a connection: {e}"));
                sleep(ACCEPT_RETRY).await;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveSender {
    connection_id: u64,
    peer: IpAddr,
}

struct Receiver {
    state: Arc<Mutex<AppState>>,
    /// The connection that updates the state. If you need both locks, lock `state` first.
    active: Mutex<Option<ActiveSender>>,
}

impl Receiver {
    fn new(state: Arc<Mutex<AppState>>) -> Self {
        Self {
            state,
            active: Mutex::new(None),
        }
    }

    fn report(&self, error_type: &str, message: String) {
        report(&self.state, ParseError::new("Network", error_type, message));
    }
}

/// One connection. When it drops, the app shows that the sender is disconnected, but only if this
/// connection was the active one.
struct Connection {
    receiver: Arc<Receiver>,
    id: u64,
    peer: IpAddr,
}

impl Connection {
    async fn serve<R: AsyncRead + Unpin>(self, reader: R) {
        let codec = LengthDelimitedCodec::builder()
            .max_frame_length(MAX_FRAME_BYTES)
            .new_codec();
        let mut frames = FramedRead::new(reader, codec);
        let mut last_report = Instant::now();
        let mut frame_count = 0u64;

        loop {
            let limit = if self.is_active() {
                SENDER_TIMEOUT
            } else {
                IDLE_TIMEOUT
            };
            let bytes = match timeout(limit, frames.next()).await {
                Ok(Some(Ok(bytes))) => bytes,
                Ok(Some(Err(e))) => {
                    self.receiver
                        .report("IO", format!("Lost the sender at {}: {e}", self.peer));
                    return;
                }
                Ok(None) => return,
                Err(_) if self.is_active() => {
                    self.release();
                    continue;
                }
                Err(_) => return,
            };
            let frame = match TelemetryFrame::decode(&bytes) {
                Ok(frame) => frame,
                Err(e) => {
                    let message = format!("Refused the sender at {}. {e}", self.peer);
                    let error = ParseError::new("TelemetryFrame", "Protocol", message);
                    report(&self.receiver.state, error.with_data_preview(&bytes, 32));
                    return;
                }
            };
            if let Err(active) = self.update(frame) {
                self.receiver.report(
                    "Sender",
                    format!(
                        "Refused the sender at {}, because the sender at {} is active. The app \
                         shows one car at a time. Stop one of the senders.",
                        self.peer, active.peer
                    ),
                );
                return;
            }

            frame_count += 1;
            if last_report.elapsed().as_secs() >= 1 {
                self.receiver.state.lock().unwrap().update_hz(frame_count);
                frame_count = 0;
                last_report = Instant::now();
            }
        }
    }

    fn is_active(&self) -> bool {
        self.receiver
            .active
            .lock()
            .unwrap()
            .is_some_and(|active| active.connection_id == self.id)
    }

    /// Puts the frame in the state, and makes this connection active if no other one is. Returns
    /// the other sender if there is one.
    fn update(&self, frame: TelemetryFrame) -> Result<(), ActiveSender> {
        let mut state = self.receiver.state.lock().unwrap();
        {
            let mut active = self.receiver.active.lock().unwrap();
            match *active {
                Some(other) if other.connection_id != self.id => return Err(other),
                Some(_) => {}
                None => {
                    *active = Some(ActiveSender {
                        connection_id: self.id,
                        peer: self.peer,
                    });
                }
            }
        }

        let latency = current_time_ms().saturating_sub(frame.timestamp_ms);
        // A panic while the state is locked would make each later lock fail, and the windows would
        // close during a race.
        let result = catch_unwind(AssertUnwindSafe(|| state.update(frame, latency)));
        if result.is_err() {
            state.reset();
            drop(state);
            self.receiver.report(
                "Internal",
                "The app could not calculate the strategy, so the lap data starts again. Send the \
                 log to the developer."
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn release(&self) {
        let mut state = self.receiver.state.lock().unwrap();
        let mut active = self.receiver.active.lock().unwrap();
        if active.is_some_and(|active| active.connection_id == self.id) {
            *active = None;
            state.connected = false;
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::net::Ipv4Addr;
    use deku::DekuContainerWrite;

    /// The length and the bytes of a frame, as the sender writes them.
    fn frame_bytes(frame: &TelemetryFrame) -> Vec<u8> {
        let body = frame.to_bytes().expect("the frame is valid");
        let mut bytes = (body.len() as u32).to_be_bytes().to_vec();
        bytes.extend(body);
        bytes
    }

    fn frame(session_time: f64, fuel_level: f32) -> TelemetryFrame {
        TelemetryFrame {
            sub_session_id: 1,
            session_time,
            fuel_level,
            lap_current: 1,
            ..TelemetryFrame::default()
        }
    }

    fn receiver() -> Arc<Receiver> {
        Arc::new(Receiver::new(Arc::new(Mutex::new(AppState::new()))))
    }

    fn connection(receiver: &Arc<Receiver>, id: u64) -> Connection {
        Connection {
            receiver: receiver.clone(),
            id,
            peer: IpAddr::V4(Ipv4Addr::new(10, 0, 0, id as u8)),
        }
    }

    fn messages(receiver: &Receiver) -> Vec<String> {
        let state = receiver.state.lock().unwrap();
        state
            .parse_errors
            .iter()
            .map(|e| e.message.clone())
            .collect()
    }

    #[test]
    fn a_closed_connection_shows_disconnected() {
        let receiver = receiver();
        let first = connection(&receiver, 1);
        assert_eq!(first.update(frame(1.0, 20.0)), Ok(()));
        assert!(receiver.state.lock().unwrap().connected);
        drop(first);
        assert!(!receiver.state.lock().unwrap().connected);
    }

    #[test]
    fn a_second_sender_does_not_change_the_state() {
        let receiver = receiver();
        let first = connection(&receiver, 1);
        let second = connection(&receiver, 2);
        assert_eq!(first.update(frame(1.0, 20.0)), Ok(()));
        let refused = second.update(frame(1.0, 5.0)).expect_err("refused");
        assert_eq!(refused.connection_id, 1);
        drop(second);
        {
            let state = receiver.state.lock().unwrap();
            assert!(state.connected);
            assert_eq!(state.latest_frame.fuel_level, 20.0);
        }

        // After the first sender goes, a different one can become active.
        first.release();
        let third = connection(&receiver, 3);
        assert_eq!(third.update(frame(2.0, 5.0)), Ok(()));
        // The first connection ends after it was released.
        drop(first);
        assert!(receiver.state.lock().unwrap().connected);
    }

    #[test]
    fn a_reconnect_keeps_the_laps_of_the_same_session_only() {
        for (next, keeps_laps) in [
            (frame(200.0, 15.0), true),
            (frame(5.0, 15.0), false),
            (
                TelemetryFrame {
                    sub_session_id: 7,
                    ..frame(200.0, 15.0)
                },
                false,
            ),
        ] {
            let receiver = receiver();
            let first = connection(&receiver, 1);
            first.update(frame(100.0, 20.0)).expect("active");
            first
                .update(TelemetryFrame {
                    lap_current: 2,
                    ..frame(130.0, 18.0)
                })
                .expect("active");
            drop(first);
            let second = connection(&receiver, 2);
            second.update(next).expect("active");
            let state = receiver.state.lock().unwrap();
            assert_eq!(!state.lap_data.is_empty(), keeps_laps);
        }
    }

    #[tokio::test]
    async fn serve_reads_frames_until_the_sender_closes() {
        let receiver = receiver();
        let mut bytes = frame_bytes(&frame(1.0, 20.0));
        bytes.extend(frame_bytes(&frame(2.0, 19.0)));
        connection(&receiver, 1).serve(&bytes[..]).await;
        assert_eq!(messages(&receiver), Vec::<String>::new());
        let state = receiver.state.lock().unwrap();
        assert_eq!(state.latest_frame.fuel_level, 19.0);
        assert!(!state.connected);
    }

    #[tokio::test]
    async fn serve_refuses_data_that_it_cannot_use() {
        let old_version = frame_bytes(&TelemetryFrame {
            version: 3,
            ..frame(1.0, 20.0)
        });
        for (bytes, expected) in [
            (&old_version[..], "protocol version 3"),
            (b"\0\0\0\x01\0", "only 1 bytes"),
            // As a length, "GET " is more than 1 GB.
            (b"GET / HTTP/1.1\r\n\r\n", "Lost the sender at 10.0.0.1"),
        ] {
            let receiver = receiver();
            connection(&receiver, 1).serve(bytes).await;
            let messages = messages(&receiver);
            assert_eq!(messages.len(), 1);
            assert!(messages[0].contains(expected), "{messages:?}");
            assert_eq!(receiver.state.lock().unwrap().frame_count, 0);
        }
    }

    #[tokio::test]
    async fn serve_reports_a_second_sender() {
        let receiver = receiver();
        let first = connection(&receiver, 1);
        first.update(frame(1.0, 20.0)).expect("active");
        let bytes = frame_bytes(&frame(1.0, 5.0));
        connection(&receiver, 2).serve(&bytes[..]).await;
        let messages = messages(&receiver);
        assert!(
            messages[0]
                .starts_with("Refused the sender at 10.0.0.2, because the sender at 10.0.0.1"),
            "{messages:?}"
        );
    }
}
