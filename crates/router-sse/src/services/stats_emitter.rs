//! The stats emitter, as a broadcast channel.
//!
//! A process-wide emitter fires `"update"` when a request's usage is saved and
//! `"pending"` when a request is tracked, each behind a debounce so a burst of
//! writes produces one SSE frame. [`DEBOUNCE`] is 250 ms for both events.
//!
//! `router-db/src/stats.rs` owns the write path and cannot reach this module
//! (no dependency edge back to `router-sse`), so the call sites emit: the chat
//! handler's `DbHooks::track_pending_request` fires [`emit_pending`], and its
//! `build_save_usage` fires [`emit_update`] when a new history row landed.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::broadcast;

/// `scheduleStatsEvent`'s debounce window.
pub const DEBOUNCE: Duration = Duration::from_millis(250);

/// The two events the emitter sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsEvent {
    /// A request finished and the full stats need a recalc.
    Update,
    /// A request started or ended; only the live fields changed.
    Pending,
}

static SENDER: OnceLock<broadcast::Sender<StatsEvent>> = OnceLock::new();

fn sender() -> &'static broadcast::Sender<StatsEvent> {
    SENDER.get_or_init(|| broadcast::channel(16).0)
}

/// Subscribe to stats events. A receiver only sees events sent after it is
/// created, which is what the SSE handler wants: its first frame is the
/// snapshot it builds itself.
pub fn subscribe() -> broadcast::Receiver<StatsEvent> {
    sender().subscribe()
}

/// How many streams are listening now.
pub fn subscriber_count() -> usize {
    sender().receiver_count()
}

static UPDATE_SCHEDULED: AtomicBool = AtomicBool::new(false);
static PENDING_SCHEDULED: AtomicBool = AtomicBool::new(false);

/// `scheduleStatsEvent(event)`: one event per debounce window, later calls
/// inside the window are dropped rather than queued.
fn schedule(
    event: StatsEvent,
    flag: &'static AtomicBool,
    sender: &'static broadcast::Sender<StatsEvent>,
) {
    if flag.swap(true, Ordering::SeqCst) {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        // No runtime to debounce on; send now so a sync caller still works.
        flag.store(false, Ordering::SeqCst);
        let _ = sender.send(event);
        return;
    };
    handle.spawn(async move {
        tokio::time::sleep(DEBOUNCE).await;
        flag.store(false, Ordering::SeqCst);
        let _ = sender.send(event);
    });
}

/// `statsEmitter.emit("update")`, debounced.
pub fn emit_update() {
    schedule(StatsEvent::Update, &UPDATE_SCHEDULED, sender());
}

/// `statsEmitter.emit("pending")`, debounced.
pub fn emit_pending() {
    schedule(StatsEvent::Pending, &PENDING_SCHEDULED, sender());
}

#[cfg(test)]
mod tests {
    use super::*;

    // The process-wide channel also carries events from other tests that record
    // usage, so counting events needs a private flag and channel.
    #[tokio::test]
    async fn a_burst_collapses_to_one_event() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        static CHANNEL: OnceLock<broadcast::Sender<StatsEvent>> = OnceLock::new();
        let sender = CHANNEL.get_or_init(|| broadcast::channel(16).0);
        let mut rx = sender.subscribe();
        schedule(StatsEvent::Update, &FLAG, sender);
        schedule(StatsEvent::Update, &FLAG, sender);
        let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("an event arrives")
            .unwrap();
        assert_eq!(first, StatsEvent::Update);
        assert!(
            tokio::time::timeout(Duration::from_millis(400), rx.recv())
                .await
                .is_err(),
            "the second call inside the window must not be queued"
        );
    }

    #[tokio::test]
    async fn emit_update_reaches_a_subscriber() {
        let mut rx = subscribe();
        emit_update();
        tokio::time::timeout(Duration::from_secs(2), async {
            while rx.recv().await.unwrap() != StatsEvent::Update {}
        })
        .await
        .expect("an update arrives");
    }
}
