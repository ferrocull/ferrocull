use std::time::Duration;

use iced::futures::SinkExt;

use crate::messages::{Message, sources};

/// How long the device stream waits for another event before taking a burst as
/// over.
const DEVICE_EVENT_QUIET_WINDOW: Duration = Duration::from_millis(200);

/// How long the device stream absorbs a burst before taking it as over even
/// though events keep arriving.
const DEVICE_EVENT_BURST_LIMIT: Duration = Duration::from_secs(2);

/// Subscription that turns storage hotplug events into source rescans,
/// replacing the periodic poll. The device watcher emits an event on every
/// plug, unplug, mount, or unmount, and a burst of them collapses into a single
/// `RefreshSources`. The rescan reads the authoritative, per-drive-deduped
/// device list, so the event payload itself is unused — only the
/// "something changed" signal matters.
pub(super) fn device_events() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        16,
        |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            let (tx, mut rx) =
                tokio::sync::mpsc::unbounded_channel::<ferrocull_devices::DeviceEvent>();

            let _watcher = tokio::spawn(async move {
                if let Err(e) = ferrocull_devices::watch(tx).await {
                    tracing::error!("device watch ended: {e}");
                }
            });

            while rx.recv().await.is_some() {
                absorb_burst(&mut rx).await;

                if output
                    .send(Message::Sources(sources::Message::RefreshSources))
                    .await
                    .is_err()
                {
                    break; // application closed
                }
            }
        },
    )
}

/// Drops the device events that keep arriving right behind the one already
/// received, returning once the channel has been quiet for
/// `DEVICE_EVENT_QUIET_WINDOW`, has closed, or has been absorbed for
/// `DEVICE_EVENT_BURST_LIMIT`.
///
/// One card insertion reaches the watcher as several events, the appearance
/// followed by the mount that settles about a hundred milliseconds later, and
/// the watch replays every attached card when it starts. Absorbing the burst
/// leaves one rescan instead of one per event. The quiet window restarts on
/// every event, so the total bound is what keeps a stream of description
/// changes that never falls quiet from postponing the rescan indefinitely.
async fn absorb_burst(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<ferrocull_devices::DeviceEvent>,
) {
    let deadline = tokio::time::Instant::now() + DEVICE_EVENT_BURST_LIMIT;

    while tokio::time::Instant::now() < deadline {
        let quiet = tokio::time::Instant::now() + DEVICE_EVENT_QUIET_WINDOW;

        if !matches!(
            tokio::time::timeout_at(quiet.min(deadline), rx.recv()).await,
            Ok(Some(_))
        ) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use ferrocull_devices::DeviceEvent;
    use tokio::{
        sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        time::{Instant, sleep},
    };

    use super::{DEVICE_EVENT_BURST_LIMIT, DEVICE_EVENT_QUIET_WINDOW, absorb_burst};

    fn unplugged(device: &str) -> DeviceEvent {
        DeviceEvent::Removed {
            device_path: PathBuf::from(device),
        }
    }

    /// Runs `absorb_burst` and returns how long it took on the paused clock.
    async fn time_absorbed(rx: &mut UnboundedReceiver<DeviceEvent>) -> Duration {
        let start = Instant::now();
        absorb_burst(rx).await;
        start.elapsed()
    }

    /// The events span more than one quiet window, so absorbing them all
    /// needs the window to restart on each.
    #[tokio::test(start_paused = true)]
    async fn a_device_event_burst_ends_once_the_channel_falls_quiet() {
        let (tx, mut rx) = unbounded_channel();
        tokio::spawn(async move {
            for _ in 0..3 {
                sleep(DEVICE_EVENT_QUIET_WINDOW * 3 / 4).await;
                tx.send(unplugged("burst")).expect("receiver dropped");
            }
            sleep(DEVICE_EVENT_QUIET_WINDOW * 2).await;
            tx.send(unplugged("later")).expect("receiver dropped");
        });

        absorb_burst(&mut rx).await;

        let next = rx.recv().await.expect("sender dropped");
        assert!(
            matches!(&next, DeviceEvent::Removed { device_path } if device_path == "later"),
            "left {next:?} in the channel"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_event_burst_that_never_falls_quiet_ends_at_the_limit() {
        let (tx, mut rx) = unbounded_channel();
        let sender = tokio::spawn(async move {
            loop {
                sleep(DEVICE_EVENT_QUIET_WINDOW / 2).await;
                tx.send(unplugged("burst")).expect("receiver dropped");
            }
        });

        let absorbed = tokio::time::timeout(DEVICE_EVENT_BURST_LIMIT * 2, time_absorbed(&mut rx))
            .await
            .expect("burst absorbed past its limit");
        sender.abort();

        assert!(
            absorbed >= DEVICE_EVENT_BURST_LIMIT,
            "ended at {absorbed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_event_burst_ends_when_the_channel_closes() {
        let (tx, mut rx): (UnboundedSender<DeviceEvent>, _) = unbounded_channel();
        tx.send(unplugged("burst")).expect("receiver dropped");
        drop(tx);

        assert_eq!(time_absorbed(&mut rx).await, Duration::ZERO);
        assert!(rx.recv().await.is_none(), "event left in the channel");
    }
}
