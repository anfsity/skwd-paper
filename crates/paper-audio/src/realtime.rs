use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

use dbus::blocking::Connection;
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;

const RTKIT: &str = "org.freedesktop.RealtimeKit1";
const RTKIT_PATH: &str = "/org/freedesktop/RealtimeKit1";
const MAX_PRIORITY: &str = "MaxRealtimePriority";
const RT_BUDGET: &str = "RTTimeUSecMax";
const MIN_NICE: &str = "MinNiceLevel";
const MAKE_REALTIME: &str = "MakeThreadRealtime";
const MAKE_HIGH_PRIORITY: &str = "MakeThreadHighPriority";
const OUTCOME_SEPARATOR: &str = ", ";
const RTKIT_TIMEOUT: Duration = Duration::from_secs(1);
const LANE_WAIT: Duration = Duration::from_secs(5);
const CALLBACK_PRIORITY: i32 = 20;
const DECODE_NICE: i32 = -11;
const LANES: usize = 2;
const THREAD: &str = "skwd-audio-priority";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lane {
    Callback,
    Decode,
}

pub(crate) fn priority(max: i32) -> u32 {
    CALLBACK_PRIORITY.min(max).max(0) as u32
}

pub(crate) fn nice(min: i32) -> i32 {
    DECODE_NICE.max(min)
}

fn raise(
    rtkit: &dbus::blocking::Proxy<'_, &Connection>,
    lane: Lane,
    thread: u64,
) -> Result<String, dbus::Error> {
    match lane {
        Lane::Callback => {
            let max: i32 = rtkit.get(RTKIT, MAX_PRIORITY)?;
            let budget: i64 = rtkit.get(RTKIT, RT_BUDGET)?;
            paper_runtime::limit_realtime(budget as u64)
                .map_err(|error| dbus::Error::new_failed(&error.to_string()))?;
            rtkit.method_call::<(), _, _, _>(RTKIT, MAKE_REALTIME, (thread, priority(max)))?;
            Ok(format!("callback realtime priority {}", priority(max)))
        }
        Lane::Decode => {
            let min: i32 = rtkit.get(RTKIT, MIN_NICE)?;
            rtkit.method_call::<(), _, _, _>(RTKIT, MAKE_HIGH_PRIORITY, (thread, nice(min)))?;
            Ok(format!("decode nice {}", nice(min)))
        }
    }
}

fn promote(lanes: &Receiver<(Lane, u64)>) {
    let connection = match Connection::new_system() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::info!("audio priority unchanged, no system bus: {error}");
            return;
        }
    };
    let rtkit = connection.with_proxy(RTKIT, RTKIT_PATH, RTKIT_TIMEOUT);
    let mut outcome = Vec::with_capacity(LANES);
    while let Ok((lane, thread)) = lanes.recv_timeout(LANE_WAIT) {
        match raise(&rtkit, lane, thread) {
            Ok(raised) => outcome.push(raised),
            Err(error) => outcome.push(format!("{lane:?} unchanged ({error})")),
        }
        if outcome.len() == LANES {
            break;
        }
    }
    tracing::info!("audio priority: {}", outcome.join(OUTCOME_SEPARATOR));
}

pub(crate) fn lanes() -> SyncSender<(Lane, u64)> {
    let (sender, receiver) = sync_channel(LANES);
    if let Err(error) =
        std::thread::Builder::new().name(THREAD.into()).spawn(move || promote(&receiver))
    {
        tracing::info!("audio priority unchanged: {error}");
    }
    sender
}

#[cfg(test)]
#[path = "realtime_tests.rs"]
mod tests;
