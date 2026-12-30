//! Sends the iRacing telemetry to the receiver.

use crate::frame::{PitTracker, SessionValues, telemetry_frame};
use crate::irsdk::IrSdkClient;
use crate::shared_memory::IracingMemory;
use anyhow::{Context, Result};
use bytes::Bytes;
use checking_fuel::{SenderState, SenderStatus};
use deku::DekuContainerWrite;
use futures::SinkExt;
use std::sync::{Arc, Mutex};
use tokio::net::TcpStream;
use tokio::time::{Duration, Instant, MissedTickBehavior, interval, sleep, timeout};
use tokio_util::codec::{FramedWrite, LengthDelimitedCodec};

/// Time between two checks if iRacing runs and has a session.
const IRACING_CHECK_PERIOD: Duration = Duration::from_secs(1);
/// Time to wait after the connection to the receiver fails.
const RECONNECT_DELAY: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A 16 ms period gives 62.5 Hz, which is near the 60 Hz iRacing rate.
const POLL_PERIOD: Duration = Duration::from_millis(16);
/// If iRacing writes no telemetry for this time, it closed without a change of the status. The
/// iRacing SDK uses the same time.
const IRACING_TIMEOUT: Duration = Duration::from_secs(30);
/// If the receiver accepts no data for this time, the sender connects again. Without a limit, a
/// second PC that sleeps would get old telemetry after it starts again.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Time between two reads of a session info that is not readable.
const SESSION_INFO_RETRY: Duration = Duration::from_secs(1);

/// Connects to iRacing and sends the telemetry to the receiver. After an error,
/// the loop tries again. It does not return.
pub async fn run_sender_loop(state: Arc<Mutex<SenderState>>) {
    loop {
        let mut client = wait_for_session(&state).await;
        match stream(&mut client, &state).await {
            Ok(()) => set_status(&state, SenderStatus::WaitingForSession),
            Err(e) => {
                let message = format!("{e:#}");
                let mut state = state.lock().unwrap();
                state.status = SenderStatus::Error(message.clone());
                state.last_error = Some(message);
            }
        }
        drop(client);
        sleep(RECONNECT_DELAY).await;
    }
}

/// Waits until iRacing writes telemetry.
async fn wait_for_session(state: &Mutex<SenderState>) -> IrSdkClient<IracingMemory> {
    loop {
        match IracingMemory::open() {
            // Usually, iRacing does not run yet. This is not an error for the user.
            Err(_) => set_status(state, SenderStatus::ConnectingToIRacing),
            Ok(memory) => {
                set_status(state, SenderStatus::WaitingForSession);
                let mut client = IrSdkClient::new(memory);
                // The first row can be from an iRacing that closed. Only a second row shows that
                // iRacing runs.
                let has_first_row = matches!(client.read_new_row(), Ok(Some(_)));
                sleep(IRACING_CHECK_PERIOD).await;
                let has_second_row = matches!(client.read_new_row(), Ok(Some(_)));
                if client.is_connected() && has_first_row && has_second_row {
                    return client;
                }
                continue;
            }
        }
        sleep(IRACING_CHECK_PERIOD).await;
    }
}

/// Sends the telemetry until iRacing disconnects. Returns an error if the receiver disconnects.
async fn stream(client: &mut IrSdkClient<IracingMemory>, state: &Mutex<SenderState>) -> Result<()> {
    set_status(state, SenderStatus::ConnectingToReceiver);
    let target = state.lock().unwrap().target_address.clone();
    let socket = timeout(CONNECT_TIMEOUT, TcpStream::connect(&target))
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| Ok(result?))
        .with_context(|| {
            format!(
                "Cannot connect to {target}. Make sure that checking runs on that PC and that its \
                 firewall permits the port"
            )
        })?;
    // Without this, the network stack can hold a frame to send it together with the next one.
    socket.set_nodelay(true)?;
    let mut framed = FramedWrite::new(socket, LengthDelimitedCodec::new());

    let mut ticker = interval(POLL_PERIOD);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut session = SessionValues::default();
    let mut pit_tracker = PitTracker::default();
    let mut known_session_info: Option<i32> = None;
    let mut next_session_info_read = Instant::now();
    let mut last_row_at = Instant::now();
    let mut last_report = Instant::now();
    let mut frames_since_report = 0u64;
    let mut frames_sent = 0u64;

    loop {
        ticker.tick().await;
        if !client.is_connected() || last_row_at.elapsed() >= IRACING_TIMEOUT {
            return Ok(());
        }

        // iRacing increments this counter when the session info changes.
        let session_info_update = client.session_info_update()?;
        if known_session_info != Some(session_info_update)
            && Instant::now() >= next_session_info_read
        {
            match client.session_info().and_then(|text| session.update(&text)) {
                Ok(()) => {
                    known_session_info = Some(session_info_update);
                    state.lock().unwrap().last_error = None;
                }
                Err(e) => {
                    next_session_info_read = Instant::now() + SESSION_INFO_RETRY;
                    state.lock().unwrap().last_error = Some(format!("{e:#}"));
                }
            }
        }

        let Some(row) = client.read_new_row()? else {
            continue;
        };
        last_row_at = Instant::now();
        let bytes = telemetry_frame(&row, &session, &mut pit_tracker)
            .to_bytes()
            .context("Cannot write the telemetry frame")?;
        timeout(SEND_TIMEOUT, framed.send(Bytes::from(bytes)))
            .await
            .with_context(|| {
                format!("{target} does not accept data. Make sure that checking runs on that PC")
            })?
            .with_context(|| {
                format!(
                    "The connection to {target} closed. If a different PC already sends to it, \
                     stop one of the senders"
                )
            })?;

        frames_since_report += 1;
        frames_sent += 1;
        if last_report.elapsed().as_secs() >= 1 {
            set_status(
                state,
                SenderStatus::Streaming {
                    hz: frames_since_report,
                    frames_sent,
                },
            );
            frames_since_report = 0;
            last_report = Instant::now();
        }
    }
}

fn set_status(state: &Mutex<SenderState>, status: SenderStatus) {
    state.lock().unwrap().status = status;
}
