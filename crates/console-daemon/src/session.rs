//! Per-client event subscriptions, bounded outbound queue and writer task.
//!
//! Each connection owns one bounded outbound channel drained by a dedicated
//! writer task. Responses are queued with backpressure so they are never lost;
//! notifications are queued with [`mpsc::Sender::try_send`] so a client that
//! stops reading can only hurt itself. Dropped notifications are reported: log
//! sequence discontinuities become `log.gap` and every other loss becomes
//! `events.dropped`, which tells the client to reload authoritative snapshots.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use console_proto::{
    DomainEvent, EVENT_NOTIFICATION_METHOD, ErrorCode, EventNotification, EventTopic,
    JsonRpcNotification, JsonRpcResponse, LogBatch, LogEntry, LogGap, MAX_LOG_BATCH_ENTRIES, RunId, ShellDataChunk,
    RpcError, ShellGap, ShellSessionId, SshDataChunk, SshGap, SshSessionId, SubscribeParams,
    SubscriptionId,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    sync::{broadcast, mpsc},
    time::MissedTickBehavior,
};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::{
    DaemonError,
    clock::utc_now,
    events::{event_run_id, topic_of},
    framing,
};

/// Queue depth per client connection.
pub(crate) const OUTBOUND_CAPACITY: usize = 512;
/// Maximum concurrent subscriptions a single session may register.
const MAX_SUBSCRIPTIONS: usize = 32;
/// Maximum number of run filters in one subscription.
const MAX_RUN_FILTERS: usize = 128;
/// Maximum events merged in one pump cycle before delivering.
const COALESCE_LIMIT: usize = 4_096;
/// Soft text budget per log notification; keeps frames far below the frame limit.
const MAX_BATCH_TEXT_BYTES: usize = 128 * 1024;
/// How often a quiet pump retries pending drop reports.
const DROP_REPORT_INTERVAL: Duration = Duration::from_millis(200);

/// One message queued towards a single client.
pub(crate) enum Outbound {
    Response(Box<JsonRpcResponse<Value>>),
    Notification(Box<JsonRpcNotification<EventNotification>>),
    /// Flushes everything queued before it and then closes the write half.
    Close,
}

/// Rejected subscription request.
pub(crate) struct SubscriptionError {
    pub(crate) field: &'static str,
    pub(crate) message: String,
}

impl SubscriptionError {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

/// A registered subscription and its per-run delivery watermarks.
pub(crate) struct Subscription {
    id: SubscriptionId,
    topics: Vec<EventTopic>,
    run_ids: Vec<RunId>,
    delivered: HashMap<RunId, u64>,
    ssh_delivered: HashMap<SshSessionId, u64>,
    shell_delivered: HashMap<ShellSessionId, u64>,
    dropped: u64,
}

impl Subscription {
    fn matches(&self, event: &DomainEvent) -> bool {
        let topic = topic_of(event);
        if !self.topics.contains(&topic) {
            return false;
        }
        if topic == EventTopic::Logs && !self.run_ids.is_empty() {
            return event_run_id(event).is_some_and(|run_id| self.run_ids.contains(run_id));
        }
        true
    }

    fn notification(&self, event: DomainEvent) -> Outbound {
        Outbound::Notification(Box::new(JsonRpcNotification::new(
            EVENT_NOTIFICATION_METHOD,
            EventNotification {
                subscription_id: self.id.clone(),
                topic: crate::events::topic_label(&event),
                occurred_at: utc_now(),
                event,
            },
        )))
    }

    fn push(&self, event: DomainEvent, outbound: &mpsc::Sender<Outbound>) -> bool {
        outbound.try_send(self.notification(event)).is_ok()
    }

    /// Tells the client how many notifications it missed since the last report.
    fn report_drops(&mut self, outbound: &mpsc::Sender<Outbound>) {
        if self.dropped == 0 {
            return;
        }
        let count = u32::try_from(self.dropped).unwrap_or(u32::MAX);
        if self.push(DomainEvent::EventsDropped { count }, outbound) {
            self.dropped = 0;
        }
    }

    fn send(&mut self, event: DomainEvent, outbound: &mpsc::Sender<Outbound>) {
        if !self.push(event, outbound) {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    fn send_log_batch(
        &mut self,
        run_id: RunId,
        entries: Vec<LogEntry>,
        outbound: &mpsc::Sender<Outbound>,
    ) {
        let Some(first) = entries.first().map(|entry| entry.seq) else {
            return;
        };
        let last = entries.last().map_or(first, |entry| entry.seq);
        if let Some(previous) = self.delivered.get(&run_id).copied() {
            if first > previous.saturating_add(1) {
                // A dropped gap report stays recoverable: the client also sees
                // the sequence jump in the batch that follows.
                let _ = self.push(
                    DomainEvent::LogGap {
                        gap: LogGap {
                            run_id: run_id.clone(),
                            first_missing_seq: previous + 1,
                            last_missing_seq: first - 1,
                        },
                    },
                    outbound,
                );
            }
        }
        let batch = LogBatch {
            run_id: run_id.clone(),
            entries,
        };
        if self.push(DomainEvent::LogAppended { batch }, outbound) {
            self.delivered.insert(run_id, last);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// Delivers one terminal chunk, reporting sequence discontinuities the
    /// same way log batches do so the client knows to re-attach.
    fn send_ssh_chunk(&mut self, chunk: SshDataChunk, outbound: &mpsc::Sender<Outbound>) {
        let session_id = chunk.session_id.clone();
        let seq = chunk.seq;
        if let Some(previous) = self.ssh_delivered.get(&session_id).copied()
            && seq > previous.saturating_add(1)
        {
            // A dropped gap report stays recoverable: the client also sees
            // the sequence jump on the chunk that follows.
            let _ = self.push(
                DomainEvent::SshGap {
                    gap: SshGap {
                        session_id: session_id.clone(),
                        first_missing_seq: previous + 1,
                        last_missing_seq: seq - 1,
                    },
                },
                outbound,
            );
        }
        if self.push(DomainEvent::SshData { chunk }, outbound) {
            self.ssh_delivered.insert(session_id, seq);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// The local-console counterpart of [`Self::send_ssh_chunk`].
    fn send_shell_chunk(&mut self, chunk: ShellDataChunk, outbound: &mpsc::Sender<Outbound>) {
        let session_id = chunk.session_id.clone();
        let seq = chunk.seq;
        if let Some(previous) = self.shell_delivered.get(&session_id).copied()
            && seq > previous.saturating_add(1)
        {
            let _ = self.push(
                DomainEvent::ShellGap {
                    gap: ShellGap {
                        session_id: session_id.clone(),
                        first_missing_seq: previous + 1,
                        last_missing_seq: seq - 1,
                    },
                },
                outbound,
            );
        }
        if self.push(DomainEvent::ShellData { chunk }, outbound) {
            self.shell_delivered.insert(session_id, seq);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

/// Subscription registry shared by the reader loop and the event pump.
pub(crate) type SubscriptionRegistry = Arc<Mutex<Vec<Subscription>>>;

/// Per-connection subscription state.
#[derive(Clone)]
pub(crate) struct ClientSession {
    subscriptions: SubscriptionRegistry,
}

impl ClientSession {
    pub(crate) fn new() -> Self {
        Self {
            subscriptions: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) fn registry(&self) -> SubscriptionRegistry {
        Arc::clone(&self.subscriptions)
    }

    /// Registers a validated subscription and returns its identifier.
    pub(crate) fn subscribe(
        &self,
        params: SubscribeParams,
    ) -> Result<SubscriptionId, SubscriptionError> {
        if params.topics.is_empty() {
            return Err(SubscriptionError::new(
                "topics",
                "at least one topic is required",
            ));
        }
        if params.run_ids.len() > MAX_RUN_FILTERS {
            return Err(SubscriptionError::new(
                "runIds",
                format!("at most {MAX_RUN_FILTERS} run filters are supported"),
            ));
        }
        if params
            .run_ids
            .iter()
            .any(|run_id| run_id.as_str().is_empty())
        {
            return Err(SubscriptionError::new(
                "runIds",
                "run identifiers must not be empty",
            ));
        }
        if !params.run_ids.is_empty() && !params.topics.contains(&EventTopic::Logs) {
            return Err(SubscriptionError::new(
                "runIds",
                "run filters require the logs topic",
            ));
        }

        let mut topics = Vec::with_capacity(params.topics.len());
        for topic in params.topics {
            if !topics.contains(&topic) {
                topics.push(topic);
            }
        }
        let mut run_ids = Vec::with_capacity(params.run_ids.len());
        for run_id in params.run_ids {
            if !run_ids.contains(&run_id) {
                run_ids.push(run_id);
            }
        }

        let mut subscriptions = lock(&self.subscriptions);
        if subscriptions.len() >= MAX_SUBSCRIPTIONS {
            return Err(SubscriptionError::new(
                "topics",
                format!("at most {MAX_SUBSCRIPTIONS} subscriptions per session are supported"),
            ));
        }
        let id = SubscriptionId::new(Uuid::new_v4().to_string());
        subscriptions.push(Subscription {
            id: id.clone(),
            topics,
            run_ids,
            delivered: HashMap::new(),
            ssh_delivered: HashMap::new(),
            shell_delivered: HashMap::new(),
            dropped: 0,
        });
        Ok(id)
    }

    /// Removes a subscription and reports whether it existed.
    pub(crate) fn unsubscribe(&self, id: &SubscriptionId) -> bool {
        let mut subscriptions = lock(&self.subscriptions);
        let before = subscriptions.len();
        subscriptions.retain(|subscription| &subscription.id != id);
        subscriptions.len() != before
    }

    /// Builds a notification for an event the caller pushes after its response.
    pub(crate) fn notification_for(
        &self,
        id: &SubscriptionId,
        event: DomainEvent,
    ) -> Option<Outbound> {
        let subscriptions = lock(&self.subscriptions);
        subscriptions
            .iter()
            .find(|subscription| &subscription.id == id)
            .map(|subscription| subscription.notification(event))
    }
}

/// Fans domain events out to one client until the connection or bus closes.
pub(crate) async fn pump_events(
    mut receiver: broadcast::Receiver<DomainEvent>,
    subscriptions: SubscriptionRegistry,
    outbound: mpsc::Sender<Outbound>,
    shutdown: CancellationToken,
) {
    let mut ticker = tokio::time::interval(DROP_REPORT_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        let mut events = Vec::new();
        let mut lagged = 0_u64;

        // A tick-only cycle still flushes drop reports, so a client that fell
        // behind during a burst learns about it even if the bus goes quiet.
        let received = tokio::select! {
            () = shutdown.cancelled() => break,
            _ = ticker.tick() => None,
            received = receiver.recv() => Some(received),
        };
        match received {
            None => {}
            Some(Ok(event)) => events.push(event),
            Some(Err(broadcast::error::RecvError::Lagged(count))) => lagged = count,
            Some(Err(broadcast::error::RecvError::Closed)) => break,
        }

        // Coalesce whatever is already queued so log floods become batches.
        while events.len() < COALESCE_LIMIT {
            match receiver.try_recv() {
                Ok(event) => events.push(event),
                Err(broadcast::error::TryRecvError::Lagged(count)) => {
                    lagged = lagged.saturating_add(count);
                }
                Err(broadcast::error::TryRecvError::Empty)
                | Err(broadcast::error::TryRecvError::Closed) => break,
            }
        }

        {
            let mut registered = lock(&subscriptions);
            for subscription in registered.iter_mut() {
                subscription.dropped = subscription.dropped.saturating_add(lagged);
                deliver(subscription, &events, &outbound);
            }
        }

        if outbound.is_closed() {
            break;
        }
    }
    debug!("client event pump stopped");
}

fn deliver(
    subscription: &mut Subscription,
    events: &[DomainEvent],
    outbound: &mpsc::Sender<Outbound>,
) {
    subscription.report_drops(outbound);

    let mut index = 0;
    while index < events.len() {
        if !subscription.matches(&events[index]) {
            index += 1;
            continue;
        }
        if let DomainEvent::SshData { chunk } = &events[index] {
            // Chunks are already coalesced by the SSH session pump; delivering
            // them one by one keeps the per-session watermark simple.
            subscription.send_ssh_chunk(chunk.clone(), outbound);
            index += 1;
            continue;
        }
        if let DomainEvent::ShellData { chunk } = &events[index] {
            subscription.send_shell_chunk(chunk.clone(), outbound);
            index += 1;
            continue;
        }
        let DomainEvent::LogAppended { batch } = &events[index] else {
            let event = events[index].clone();
            index += 1;
            subscription.send(event, outbound);
            continue;
        };

        let run_id = batch.run_id.clone();
        let mut entries = batch.entries.clone();
        let mut bytes = text_bytes(&entries);
        index += 1;
        while index < events.len()
            && entries.len() < MAX_LOG_BATCH_ENTRIES
            && bytes < MAX_BATCH_TEXT_BYTES
        {
            let DomainEvent::LogAppended { batch: next } = &events[index] else {
                break;
            };
            if next.run_id != run_id {
                break;
            }
            bytes += text_bytes(&next.entries);
            entries.extend(next.entries.iter().cloned());
            index += 1;
        }
        subscription.send_log_batch(run_id, entries, outbound);
    }
}

fn text_bytes(entries: &[LogEntry]) -> usize {
    entries.iter().map(|entry| entry.text.len()).sum()
}

/// Drains the outbound queue onto the socket until the client goes away.
pub(crate) async fn write_outbound<W>(mut writer: W, mut receiver: mpsc::Receiver<Outbound>)
where
    W: AsyncWrite + Unpin,
{
    while let Some(message) = receiver.recv().await {
        let result = match &message {
            Outbound::Response(response) => {
                framing::write_frame(&mut writer, response.as_ref()).await
            }
            Outbound::Notification(notification) => {
                framing::write_frame(&mut writer, notification.as_ref()).await
            }
            Outbound::Close => break,
        };

        match result {
            Ok(()) => {}
            // An oversized frame must not take the connection down, and must not
            // vanish either: a lost response leaves the caller waiting for its
            // whole request timeout (a terminal replay then looks frozen), and a
            // lost notification leaves the client with a silent hole.
            Err(DaemonError::FrameTooLarge(limit)) => {
                let Some(replacement) = oversized_replacement(&message, limit) else {
                    continue;
                };
                let written = match &replacement {
                    Outbound::Response(response) => {
                        framing::write_frame(&mut writer, response.as_ref()).await
                    }
                    Outbound::Notification(notification) => {
                        framing::write_frame(&mut writer, notification.as_ref()).await
                    }
                    Outbound::Close => Ok(()),
                };
                if let Err(error) = written {
                    debug!(%error, "outbound writer stopped");
                    return;
                }
            }
            Err(error) => {
                debug!(%error, "outbound writer stopped");
                return;
            }
        }
    }
    let _ = writer.shutdown().await;
}

/// Builds the small frame sent in place of one that exceeded `limit`.
///
/// A response becomes an error with the same id, so the caller fails fast and
/// can retry or page; a notification becomes `events.dropped` on the same
/// subscription, which makes the client resynchronize from snapshots.
fn oversized_replacement(message: &Outbound, limit: usize) -> Option<Outbound> {
    match message {
        Outbound::Response(response) => {
            let bytes = serde_json::to_vec(response.as_ref()).map_or(0, |encoded| encoded.len());
            let (id, shape) = match response.as_ref() {
                JsonRpcResponse::Success(success) => {
                    let shape = success.result.as_object().map_or_else(
                        || "non-object".to_owned(),
                        |object| object.keys().cloned().collect::<Vec<_>>().join(","),
                    );
                    (Some(success.id.clone()), shape)
                }
                JsonRpcResponse::Failure(failure) => (failure.id.clone(), "error".to_owned()),
            };
            warn!(
                limit,
                bytes,
                id = ?id,
                result_fields = %shape,
                "replaced an oversized response with an error"
            );
            Some(Outbound::Response(Box::new(JsonRpcResponse::failure(
                id,
                RpcError::new(
                    ErrorCode::InternalError,
                    format!("the response exceeded the {limit}-byte IPC frame limit"),
                )
                .with_data(json!({ "maxBytes": limit, "bytes": bytes })),
            ))))
        }
        Outbound::Notification(notification) => {
            let bytes =
                serde_json::to_vec(notification.as_ref()).map_or(0, |encoded| encoded.len());
            warn!(
                limit,
                bytes,
                topic = %notification.params.topic,
                "replaced an oversized notification with events.dropped"
            );
            let event = DomainEvent::EventsDropped { count: 1 };
            Some(Outbound::Notification(Box::new(JsonRpcNotification::new(
                EVENT_NOTIFICATION_METHOD,
                EventNotification {
                    subscription_id: notification.params.subscription_id.clone(),
                    topic: crate::events::topic_label(&event),
                    occurred_at: utc_now(),
                    event,
                },
            ))))
        }
        Outbound::Close => None,
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use console_proto::{JsonRpcResponse, MAX_FRAME_BYTES, RequestId, SubscriptionId};
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        sync::mpsc,
    };

    use super::*;

    async fn frames_written(messages: Vec<Outbound>) -> Vec<Value> {
        let (client, server) = tokio::io::duplex(4 * MAX_FRAME_BYTES);
        let (sender, receiver) = mpsc::channel(16);
        let writer = tokio::spawn(write_outbound(server, receiver));
        for message in messages {
            sender.send(message).await.expect("queue should accept");
        }
        drop(sender);
        writer.await.expect("writer should finish");
        let mut lines = BufReader::new(client).lines();
        let mut frames = Vec::new();
        while let Some(line) = lines.next_line().await.expect("frames should read") {
            frames.push(serde_json::from_str(&line).expect("frame should be JSON"));
        }
        frames
    }

    #[tokio::test]
    async fn an_oversized_response_becomes_an_error_with_the_same_id() {
        let huge = "x".repeat(MAX_FRAME_BYTES + 16);
        let frames = frames_written(vec![
            Outbound::Response(Box::new(JsonRpcResponse::success(
                RequestId::Number(7),
                json!({ "chunks": huge }),
            ))),
            Outbound::Response(Box::new(JsonRpcResponse::success(
                RequestId::Number(8),
                json!({ "ok": true }),
            ))),
        ])
        .await;

        assert_eq!(frames.len(), 2, "nothing may be silently dropped");
        assert_eq!(frames[0]["id"], 7);
        assert_eq!(frames[0]["error"]["code"], ErrorCode::InternalError.value());
        assert_eq!(frames[0]["error"]["data"]["maxBytes"], MAX_FRAME_BYTES);
        assert!(frames[0].get("result").is_none());
        assert_eq!(frames[1]["id"], 8, "the connection keeps working");
        assert_eq!(frames[1]["result"]["ok"], true);
    }

    #[tokio::test]
    async fn an_oversized_notification_becomes_events_dropped() {
        let chunk = ShellDataChunk {
            session_id: ShellSessionId::new("shell-1"),
            seq: 1,
            data_base64: "A".repeat(MAX_FRAME_BYTES + 16),
        };
        let event = DomainEvent::ShellData { chunk };
        let notification = Outbound::Notification(Box::new(JsonRpcNotification::new(
            EVENT_NOTIFICATION_METHOD,
            EventNotification {
                subscription_id: SubscriptionId::new("sub-1"),
                topic: crate::events::topic_label(&event),
                occurred_at: utc_now(),
                event,
            },
        )));
        let frames = frames_written(vec![notification]).await;

        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["params"]["subscriptionId"], "sub-1");
        assert_eq!(frames[0]["params"]["type"], "events.dropped");
    }
}
