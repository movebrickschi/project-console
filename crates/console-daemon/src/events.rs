//! In-process domain event publication and topic classification.
//!
//! The bus is a bounded broadcast source. Every client connection owns its own
//! receiver, subscription set and outbound queue (see [`crate::session`]), so a
//! single slow consumer can never stall publication or another client.

use console_proto::{DomainEvent, EventTopic, RunId};
use tokio::sync::broadcast;

const DEFAULT_EVENT_CAPACITY: usize = 1_024;

#[derive(Clone)]
pub(crate) struct DomainEventBus {
    sender: broadcast::Sender<DomainEvent>,
}

impl Default for DomainEventBus {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_EVENT_CAPACITY)
    }
}

impl DomainEventBus {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self { sender }
    }

    pub(crate) fn publish(&self, event: DomainEvent) {
        // A daemon can legitimately have no subscribed GUI clients.
        let _ = self.sender.send(event);
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.sender.subscribe()
    }

    /// Whether any client connection is currently receiving events. Periodic
    /// producers use this to stand down while no GUI is attached.
    pub(crate) fn has_subscribers(&self) -> bool {
        self.sender.receiver_count() > 0
    }
}

/// Returns the topic that owns an event.
pub(crate) fn topic_of(event: &DomainEvent) -> EventTopic {
    match event {
        DomainEvent::ProjectCreated { .. }
        | DomainEvent::ProjectUpdated { .. }
        | DomainEvent::ProjectArchived { .. }
        | DomainEvent::ProjectRestored { .. }
        | DomainEvent::ProjectDeleted { .. } => EventTopic::Projects,
        DomainEvent::CommandCreated { .. }
        | DomainEvent::CommandUpdated { .. }
        | DomainEvent::CommandDeleted { .. }
        | DomainEvent::CommandReordered { .. } => EventTopic::Commands,
        DomainEvent::RunStatusChanged { .. } => EventTopic::Runs,
        DomainEvent::LogAppended { .. } | DomainEvent::LogGap { .. } => EventTopic::Logs,
        DomainEvent::SshData { .. }
        | DomainEvent::SshGap { .. }
        | DomainEvent::SshSessionChanged { .. }
        | DomainEvent::SshMonitorUpdated { .. } => EventTopic::Ssh,
        DomainEvent::ShellData { .. }
        | DomainEvent::ShellGap { .. }
        | DomainEvent::ShellSessionChanged { .. } => EventTopic::Shell,
        DomainEvent::SftpSessionChanged { .. } | DomainEvent::SftpTransferChanged { .. } => {
            EventTopic::Sftp
        }
        DomainEvent::DaemonHealth { .. } | DomainEvent::EventsDropped { .. } => EventTopic::Daemon,
    }
}

/// Returns the wire topic label, including the run scope for log events.
pub(crate) fn topic_label(event: &DomainEvent) -> String {
    match event_run_id(event) {
        Some(run_id) => format!("logs:{run_id}"),
        None => topic_name(topic_of(event)).to_owned(),
    }
}

/// Returns the stable label of a topic without a run scope.
pub(crate) const fn topic_name(topic: EventTopic) -> &'static str {
    match topic {
        EventTopic::Projects => "projects",
        EventTopic::Commands => "commands",
        EventTopic::Runs => "runs",
        EventTopic::Logs => "logs",
        EventTopic::Ssh => "ssh",
        EventTopic::Shell => "shell",
        EventTopic::Sftp => "sftp",
        EventTopic::Daemon => "daemon",
    }
}

/// Returns the run a log event is scoped to.
pub(crate) fn event_run_id(event: &DomainEvent) -> Option<&RunId> {
    match event {
        DomainEvent::LogAppended { batch } => Some(&batch.run_id),
        DomainEvent::LogGap { gap } => Some(&gap.run_id),
        _ => None,
    }
}
