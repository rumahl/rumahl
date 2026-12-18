use rumahl_core::UserId;
use rumahl_ui_contracts::ShellEvent;
use tokio::sync::broadcast;

/// A message on the shell event bus: either targeted at one user, or a system
/// lifecycle signal that every connected client must see.
#[derive(Clone)]
pub enum ShellEventMessage {
    ForUser(UserId, ShellEvent),
    ForAll(ShellEvent),
}

pub type EventReceiver = broadcast::Receiver<ShellEventMessage>;

/// Replace this with a durable event feed without changing the WebSocket route.
pub trait ShellEventSource: Send + Sync + 'static {
    fn subscribe(&self) -> EventReceiver;
    /// Delivers a system event to every connected client. Used for OS-wide
    /// state such as severe-weather warnings, which are not user-scoped.
    fn publish_all(&self, event: ShellEvent);
    /// Delivers an event to one account's connected sessions. Operations that
    /// belong to one user stay scoped to that user.
    fn publish_user(&self, user_id: UserId, event: ShellEvent) {
        let _ = user_id;
        self.publish_all(event);
    }
}

#[derive(Clone)]
pub struct InMemoryShellEvents {
    sender: broadcast::Sender<ShellEventMessage>,
}

impl InMemoryShellEvents {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self { sender }
    }

    pub fn publish(&self, user_id: UserId, event: ShellEvent) {
        let _ = self.sender.send(ShellEventMessage::ForUser(user_id, event));
    }

    /// Deliver an event to every connected client, regardless of account.
    pub fn publish_all(&self, event: ShellEvent) {
        let _ = self.sender.send(ShellEventMessage::ForAll(event));
    }
}

impl ShellEventSource for InMemoryShellEvents {
    fn subscribe(&self) -> EventReceiver {
        self.sender.subscribe()
    }

    fn publish_all(&self, event: ShellEvent) {
        let _ = self.sender.send(ShellEventMessage::ForAll(event));
    }

    fn publish_user(&self, user_id: UserId, event: ShellEvent) {
        let _ = self.sender.send(ShellEventMessage::ForUser(user_id, event));
    }
}
