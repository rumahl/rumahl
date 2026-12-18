//! Optional streamed-app sessions. The Shell never depends on this provider
//! for its own snapshot, events, or recovery paths.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use rand::Rng;
use rumahl_core::{
    AuditAction, AuditActor, AuditLog, AuditOutcome, FileError, InstallationId, NewAuditEvent,
    PersonalFiles, SessionId, UserId,
};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

use crate::runtime_notifications::{NotificationRequest, RuntimeNotifications};
use crate::{
    PolicyEngine,
    backend::ShellIdentity,
    stream_files::{PickerReply, StreamFiles},
};

const GRANT_LIFETIME: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDescriptor {
    pub id: String,
    pub title: String,
}

/// A request from the streamed guest that belongs to the host, for example
/// "open the native Files app". The guest never receives a host path it did not
/// already hold; the Shell and the app launcher apply the normal checks.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamIntent {
    pub app: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

impl StreamIntent {
    pub fn new(app: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            path: None,
            route: None,
            page: None,
        }
    }

    pub fn validate(&self) -> bool {
        valid_intent_value(&self.app, 64, false)
            && self
                .path
                .as_deref()
                .is_none_or(|value| valid_intent_value(value, 2048, true))
            && self
                .route
                .as_deref()
                .is_none_or(|value| valid_intent_value(value, 512, true))
            && self
                .page
                .as_deref()
                .is_none_or(|value| valid_intent_value(value, 128, false))
    }
}

/// One mapped toplevel in the guest compositor. `csd` says whether the client
/// draws its own window controls; the Shell uses that to avoid two titlebars.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamWindowInfo {
    pub id: String,
    pub title: String,
    #[serde(rename = "appId", default)]
    pub app_id: String,
    #[serde(
        rename = "appInstance",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub app_instance: String,
    #[serde(default)]
    pub csd: bool,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub dialog: bool,
    /// Guest output/display index; the Shell groups windows by app but streams
    /// each display through its own target.
    #[serde(default)]
    pub display: u32,
}

fn valid_window_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

impl StreamWindowInfo {
    pub fn validate(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 64
            && self.width <= 16_384
            && self.height <= 16_384
            && self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            && self.title.len() <= 256
            && self.app_id.len() <= 256
            && self.app_instance.len() <= 256
            && !self.app_instance.chars().any(char::is_control)
            && !self.title.chars().any(char::is_control)
            && !self.app_id.chars().any(char::is_control)
    }
}

/// A window lifecycle or gesture event from the guest compositor. The Shell
/// uses `move_started`/`resize_started` to take over the OS window gesture and
/// `window_closed` to close the OS window.
/// A host request aimed at one guest toplevel. The guest bridge applies it in
/// the compositor; the Shell never receives a compositor handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamWindowAction {
    Focus,
    Close,
    State(StreamWindowState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamWindowState {
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl StreamWindowAction {
    pub fn parse(value: &str, state: Option<StreamWindowState>) -> Option<Self> {
        match (value, state) {
            ("focus", None) => Some(Self::Focus),
            ("close", None) => Some(Self::Close),
            ("state", Some(state)) => Some(Self::State(state)),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::Close => "close",
            Self::State(_) => "state",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StreamWindowEvent {
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<bool>,
    /// Normalized guest-display position of the clicked window control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<u32>,
}

impl StreamWindowEvent {
    pub fn validate(&self) -> bool {
        let state = matches!(self.kind.as_str(), "minimize" | "maximize" | "fullscreen");
        let menu = self.kind == "window_menu";
        let delta = self.kind == "move_delta";
        matches!(
            self.kind.as_str(),
            "move_started"
                | "move_delta"
                | "move_ended"
                | "resize_started"
                | "resize_ended"
                | "window_closed"
                | "focus_changed"
                | "minimize"
                | "maximize"
                | "fullscreen"
                | "window_menu"
                | "toggle_maximize"
        ) && (!state || self.value.is_some())
            && (!delta || (self.x.is_some() && self.y.is_some()))
            && (!menu
                || (self.x.is_some_and(|x| (0.0..=1.0).contains(&x))
                    && self.y.is_some_and(|y| (0.0..=1.0).contains(&y))))
            && !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            && self
                .axis
                .as_deref()
                .is_none_or(|axis| matches!(axis, "both" | "horizontal" | "vertical"))
            && self.edges.as_deref().is_none_or(|edges| {
                !edges.is_empty()
                    && edges.len() <= 2
                    && edges
                        .bytes()
                        .all(|byte| matches!(byte, b'n' | b'e' | b's' | b'w'))
            })
    }
}

fn valid_intent_value(value: &str, max: usize, allow_slash: bool) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'.' | b'_' | b'-' | b' ' | b'?' | b'=' | b'&' | b':' | b'#'
                )
                || (allow_slash && byte == b'/')
        })
}

#[derive(Clone)]
pub struct StreamEndpoint {
    pub id: String,
    pub title: String,
    pub owner: ShellIdentity,
    pub socket: PathBuf,
    installation: Option<InstallationId>,
    app_id: Option<String>,
    token: Arc<Zeroizing<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamEndpointError {
    InvalidMetadata,
}

impl StreamEndpoint {
    pub fn new(
        id: &str,
        title: &str,
        owner: ShellIdentity,
        socket: impl Into<PathBuf>,
    ) -> Result<Self, StreamEndpointError> {
        if uuid::Uuid::try_parse(id)
            .ok()
            .is_none_or(|parsed| parsed.to_string() != id)
            || title.is_empty()
            || title.len() > 128
            || title.chars().any(char::is_control)
        {
            return Err(StreamEndpointError::InvalidMetadata);
        }
        let socket = socket.into();
        if !socket.is_absolute()
            || socket
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(StreamEndpointError::InvalidMetadata);
        }
        let mut random = [0_u8; 32];
        rand::rng().fill_bytes(&mut random);
        Ok(Self {
            id: id.to_owned(),
            title: title.to_owned(),
            owner,
            socket,
            installation: None,
            app_id: None,
            token: Arc::new(Zeroizing::new(hex_token(&random))),
        })
    }

    pub fn token(&self) -> &str {
        self.token.as_str()
    }

    pub fn for_installation(mut self, installation: InstallationId, app_id: Option<&str>) -> Self {
        self.installation = Some(installation);
        self.app_id = app_id.map(str::to_owned);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamProviderError {
    Unavailable,
    AlreadyRegistered,
    NotFound,
}

pub trait StreamProvider: Send + Sync + 'static {
    fn list(&self, identity: ShellIdentity) -> Result<Vec<StreamDescriptor>, StreamProviderError>;
    fn resolve(
        &self,
        identity: ShellIdentity,
        id: &str,
    ) -> Result<Option<StreamEndpoint>, StreamProviderError>;

    /// Queues a host intent produced by the guest session. Providers without a
    /// guest bridge keep the default no-op.
    fn push_intent(&self, _id: &str, _intent: StreamIntent) {}

    /// Returns and clears the session's pending intents after checking that the
    /// caller owns the session.
    fn take_intents(
        &self,
        _identity: ShellIdentity,
        _id: &str,
    ) -> Result<Vec<StreamIntent>, StreamProviderError> {
        Ok(Vec::new())
    }

    fn runtime_notifications(
        &self,
        _identity: ShellIdentity,
    ) -> Result<serde_json::Value, FileError> {
        Ok(serde_json::json!({"notifications": []}))
    }

    fn remove_runtime_notification(
        &self,
        _identity: ShellIdentity,
        _id: uuid::Uuid,
        _open: bool,
    ) -> Result<(), FileError> {
        Err(FileError::Unavailable)
    }

    fn runtime_subapps(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
    ) -> Result<serde_json::Value, FileError> {
        Err(FileError::Unavailable)
    }

    fn installed_subapps(
        &self,
        _user: UserId,
        _installation: InstallationId,
        _app: &str,
    ) -> Result<serde_json::Value, FileError> {
        Ok(serde_json::json!({"ready": false, "apps": []}))
    }

    fn launch_runtime_subapp(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _app: &str,
    ) -> Result<(), FileError> {
        Err(FileError::Unavailable)
    }

    fn begin_file_share(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _directory: bool,
    ) -> Result<serde_json::Value, FileError> {
        Err(FileError::Unavailable)
    }

    fn file_picker_info(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _request: &str,
    ) -> Result<serde_json::Value, FileError> {
        Err(FileError::Unavailable)
    }

    fn file_picker_reply(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _reply: PickerReply,
    ) -> Result<(), FileError> {
        Err(FileError::Unavailable)
    }

    fn begin_file_drag(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _file_id: &str,
        _display: u32,
        _x: f64,
        _y: f64,
    ) -> Result<serde_json::Value, FileError> {
        Err(FileError::Unavailable)
    }

    fn move_file_drag(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _token: &str,
        _x: f64,
        _y: f64,
    ) -> Result<serde_json::Value, FileError> {
        Err(FileError::Unavailable)
    }

    fn drop_file_drag(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _token: &str,
        _x: f64,
        _y: f64,
    ) -> Result<serde_json::Value, FileError> {
        Err(FileError::Unavailable)
    }

    fn cancel_file_drag(
        &self,
        _identity: ShellIdentity,
        _stream: &str,
        _token: &str,
    ) -> Result<(), FileError> {
        Err(FileError::Unavailable)
    }

    fn guest_drag_event(&self, _stream: &str, _event: &serde_json::Value) {}

    fn push_window_event(&self, _id: &str, _event: StreamWindowEvent) {}

    fn subscribe_window_events(
        &self,
        _identity: ShellIdentity,
        _id: &str,
    ) -> Result<tokio::sync::broadcast::Receiver<StreamWindowEvent>, StreamProviderError> {
        Err(StreamProviderError::Unavailable)
    }

    fn take_window_events(
        &self,
        _identity: ShellIdentity,
        _id: &str,
        _display: Option<u32>,
    ) -> Result<Vec<StreamWindowEvent>, StreamProviderError> {
        Ok(Vec::new())
    }

    fn windows_snapshot(
        &self,
        _identity: ShellIdentity,
        _id: &str,
    ) -> Result<Vec<StreamWindowInfo>, StreamProviderError> {
        Ok(Vec::new())
    }

    /// Sends a host action (focus/close) to one guest toplevel. Providers
    /// without a guest bridge keep the default unavailable error.
    fn window_action(
        &self,
        _identity: ShellIdentity,
        _id: &str,
        _action: StreamWindowAction,
        _window: &str,
    ) -> Result<(), StreamProviderError> {
        Err(StreamProviderError::Unavailable)
    }
}

/// A runtime adapter registers only already-started, isolated sessions.
/// Registrations are per login session, so another user or later login cannot
/// inherit an engine socket or a server-side access credential.
pub struct RegisteredStreamProvider {
    sessions: RwLock<HashMap<String, StreamEndpoint>>,
    intents: Mutex<HashMap<String, VecDeque<StreamIntent>>>,
    window_events: Mutex<HashMap<String, WindowEventQueue>>,
    windows: Mutex<HashMap<String, Vec<StreamWindowInfo>>>,
    /// Last known main window id. Kept after the compositor reports an empty
    /// list so an app crash can still close the OS window.
    primary: Mutex<HashMap<String, String>>,
    /// Writable bridge channels (one per live compositor connection). Host
    /// actions for a guest toplevel go through these.
    host_actions: Mutex<HashMap<String, HostActionChannel>>,
    registration: tokio::sync::Mutex<()>,
    file_access: OnceLock<StreamFiles>,
    subapp_root: OnceLock<PathBuf>,
    notification_root: OnceLock<PathBuf>,
    notifications: RuntimeNotifications,
    subapp_profiles: OnceLock<PathBuf>,
    audit: OnceLock<Arc<dyn AuditLog>>,
}

#[derive(Clone)]
struct HostActionChannel {
    sender: std::sync::mpsc::Sender<String>,
    window_state: bool,
}

struct WindowEventQueue {
    pending: VecDeque<StreamWindowEvent>,
    live: tokio::sync::broadcast::Sender<StreamWindowEvent>,
}

impl Default for WindowEventQueue {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            live: tokio::sync::broadcast::channel(64).0,
        }
    }
}

impl RegisteredStreamProvider {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            intents: Mutex::new(HashMap::new()),
            window_events: Mutex::new(HashMap::new()),
            windows: Mutex::new(HashMap::new()),
            primary: Mutex::new(HashMap::new()),
            host_actions: Mutex::new(HashMap::new()),
            registration: tokio::sync::Mutex::new(()),
            file_access: OnceLock::new(),
            subapp_root: OnceLock::new(),
            notification_root: OnceLock::new(),
            notifications: RuntimeNotifications::default(),
            subapp_profiles: OnceLock::new(),
            audit: OnceLock::new(),
        }
    }

    pub fn enable_file_picker(
        &self,
        files: Arc<dyn PersonalFiles>,
        policies: Arc<dyn PolicyEngine>,
    ) {
        let _ = self.file_access.set(StreamFiles::new(files, policies));
    }

    pub fn file_picker_enabled(&self) -> bool {
        self.file_access.get().is_some()
    }

    pub fn set_notification_root(&self, root: PathBuf) {
        let _ = self.notification_root.set(root);
    }

    pub fn set_subapp_index(&self, root: PathBuf) {
        let _ = self.subapp_root.set(root);
    }

    pub fn set_subapp_profiles(&self, root: PathBuf) {
        if let Ok(root) = root.canonicalize() {
            let _ = self.subapp_profiles.set(root);
        }
    }

    pub fn set_audit(&self, audit: Arc<dyn AuditLog>) {
        let _ = self.audit.set(audit);
    }

    fn subapp_index(&self, user: UserId, installation: InstallationId) -> Option<PathBuf> {
        self.subapp_root.get().map(|root| {
            root.join(user.to_string())
                .join(format!("{installation}.json"))
        })
    }

    pub fn audit_runtime(
        &self,
        app: &str,
        action: AuditAction,
        outcome: AuditOutcome,
        target: &str,
    ) {
        let Some(audit) = self.audit.get() else {
            return;
        };
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Ok(event) = NewAuditEvent::new(
            rumahl_core::UnixTimestamp::from_seconds(at),
            AuditActor::App(app.to_owned()),
            action,
            outcome,
        )
        .with_target(target)
        {
            let _ = audit.record(event);
        }
    }

    pub fn audit_session(
        &self,
        stream: &str,
        action: AuditAction,
        outcome: AuditOutcome,
        target: &str,
    ) {
        let app = self.sessions.read().ok().and_then(|sessions| {
            sessions
                .get(stream)
                .and_then(|session| session.app_id.clone())
        });
        if let Some(app) = app {
            self.audit_runtime(&app, action, outcome, target);
        }
    }

    /// The authenticated guest bridge passes the session id from its listener.
    /// Guest requests cannot supply or override the account.
    pub fn guest_file_request(
        &self,
        stream: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, FileError> {
        let endpoint = self
            .sessions
            .read()
            .map_err(|_| FileError::Unavailable)?
            .get(stream)
            .cloned()
            .ok_or(FileError::Missing)?;
        if body
            .get("op")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|op| {
                matches!(
                    op,
                    "notification_show" | "notification_close" | "notification_actions"
                )
            })
        {
            let root = self.notification_root.get().ok_or(FileError::Unavailable)?;
            let app = endpoint.app_id.as_deref().ok_or(FileError::Missing)?;
            let request: NotificationRequest =
                serde_json::from_value(body).map_err(|_| FileError::Invalid)?;
            return self
                .notifications
                .guest(root, endpoint.owner.user_id, stream, app, request);
        }
        let access = self.file_access.get().ok_or(FileError::Unavailable)?;
        let index = endpoint
            .installation
            .and_then(|installation| self.subapp_index(endpoint.owner.user_id, installation));
        let (reply, intent) = access.guest(stream, endpoint.owner, body, index.as_deref())?;
        if let Some(intent) = intent {
            self.push_intent(stream, intent);
        }
        Ok(reply)
    }

    fn file_picker_access(
        &self,
        identity: ShellIdentity,
        stream: &str,
    ) -> Result<&StreamFiles, FileError> {
        if !self
            .sessions
            .read()
            .map_err(|_| FileError::Unavailable)?
            .get(stream)
            .is_some_and(|endpoint| endpoint.owner == identity)
        {
            return Err(FileError::Missing);
        }
        self.file_access.get().ok_or(FileError::Unavailable)
    }

    /// Provision a server-only Selkies token before publishing the session.
    /// An alternative streaming engine can implement StreamProvider directly.
    pub async fn register_selkies(
        &self,
        endpoint: StreamEndpoint,
        master_token: &str,
    ) -> Result<(), StreamProviderError> {
        let _registration = self.registration.lock().await;
        if self
            .sessions
            .read()
            .map_err(|_| StreamProviderError::Unavailable)?
            .contains_key(&endpoint.id)
        {
            return Err(StreamProviderError::AlreadyRegistered);
        }
        provision_selkies_token(&endpoint, master_token).await?;
        self.sessions
            .write()
            .map_err(|_| StreamProviderError::Unavailable)?
            .insert(endpoint.id.clone(), endpoint);
        Ok(())
    }

    /// Registers an already-provisioned endpoint. The supervisor owns the
    /// engine token handoff; this method only publishes the opaque session.
    pub fn register_endpoint(&self, endpoint: StreamEndpoint) -> Result<(), StreamProviderError> {
        let mut sessions = self
            .sessions
            .write()
            .map_err(|_| StreamProviderError::Unavailable)?;
        if sessions.contains_key(&endpoint.id) {
            return Err(StreamProviderError::AlreadyRegistered);
        }
        sessions.insert(endpoint.id.clone(), endpoint);
        Ok(())
    }

    /// Hand a live registration to another browser session of the same
    /// account. One installation owns one browser profile, so the newest
    /// window adopts the running engine instead of starting a second one on
    /// the same profile.
    pub fn adopt(&self, id: &str, identity: ShellIdentity) -> Result<bool, StreamProviderError> {
        let mut sessions = self
            .sessions
            .write()
            .map_err(|_| StreamProviderError::Unavailable)?;
        let Some(session) = sessions.get_mut(id) else {
            return Ok(false);
        };
        if session.owner.user_id != identity.user_id {
            return Ok(false);
        }
        session.owner = identity;
        Ok(true)
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut sessions) = self.sessions.write() {
            sessions.remove(id);
        }
        if let Some(access) = self.file_access.get() {
            access.forget(id);
        }
        self.notifications.clear_actions(id);
        if let Ok(mut intents) = self.intents.lock() {
            intents.remove(id);
        }
        if let Ok(mut events) = self.window_events.lock() {
            events.remove(id);
        }
        if let Ok(mut windows) = self.windows.lock() {
            windows.remove(id);
        }
        if let Ok(mut primary) = self.primary.lock() {
            primary.remove(id);
        }
        if let Ok(mut actions) = self.host_actions.lock() {
            actions.remove(id);
        }
    }

    /// Registers the compositor's writable bridge half for host actions.
    pub fn register_host_actions(
        &self,
        id: &str,
        sender: std::sync::mpsc::Sender<String>,
        window_state: bool,
    ) {
        if let Ok(mut actions) = self.host_actions.lock() {
            actions.insert(
                id.to_owned(),
                HostActionChannel {
                    sender,
                    window_state,
                },
            );
        }
    }

    fn send_host_message(
        &self,
        id: &str,
        message: &serde_json::Value,
    ) -> Result<(), StreamProviderError> {
        let message = message.to_string();
        let channel = self
            .host_actions
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?
            .get(id)
            .cloned()
            .ok_or(StreamProviderError::Unavailable)?;
        if channel.sender.send(message).is_err() {
            self.remove_host_actions(id);
            return Err(StreamProviderError::Unavailable);
        }
        Ok(())
    }

    pub fn guest_drag_event(&self, id: &str, event: &serde_json::Value) {
        if !self
            .sessions
            .read()
            .is_ok_and(|sessions| sessions.contains_key(id))
        {
            return;
        }
        let Some(access) = self.file_access.get() else {
            return;
        };
        let Some(token) = event.get("token").and_then(|value| value.as_str()) else {
            return;
        };
        if token.len() != 32 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return;
        }
        let accepted = event
            .get("accepted")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let action = event
            .get("action")
            .and_then(|value| value.as_str())
            .unwrap_or("none");
        match event.get("type").and_then(|value| value.as_str()) {
            Some("drag_state") => access.set_drop_state(id, token, accepted, action),
            Some("drag_result") => access.set_drop_result(id, token, accepted, action),
            _ => {}
        }
    }

    pub fn remove_host_actions(&self, id: &str) {
        if let Ok(mut actions) = self.host_actions.lock() {
            actions.remove(id);
        }
    }

    /// The main toplevel of a session. The host-drawn topbar names its own
    /// events "w1"; resolving them to the actual primary keeps the topbar and
    /// the compositor in agreement even when a dialog mapped first.
    pub fn primary_window(&self, id: &str) -> Option<String> {
        if let Some(primary) = self.primary.lock().ok()?.get(id) {
            return Some(primary.clone());
        }
        self.windows
            .lock()
            .ok()?
            .get(id)?
            .first()
            .map(|window| window.id.clone())
    }

    pub fn set_windows(&self, id: &str, windows: Vec<StreamWindowInfo>) {
        if !self
            .sessions
            .read()
            .is_ok_and(|sessions| sessions.contains_key(id))
        {
            return;
        }
        let windows: Vec<_> = windows
            .into_iter()
            .filter(StreamWindowInfo::validate)
            .take(64)
            .collect();
        // Prefer the main (non-dialog) toplevel so host topbar actions and
        // the monitor's close event target the app window, not a dialog.
        let main = windows
            .iter()
            .find(|window| !window.dialog)
            .or_else(|| windows.first());
        if let Some(main) = main
            && let Ok(mut primary) = self.primary.lock()
        {
            primary.insert(id.to_owned(), main.id.clone());
        }
        if let Ok(mut map) = self.windows.lock() {
            map.insert(id.to_owned(), windows);
        }
    }

    /// True while a stream still has at least one mapped non-dialog toplevel.
    pub fn has_windows(&self, id: &str) -> bool {
        self.windows.lock().is_ok_and(|windows| {
            windows
                .get(id)
                .is_some_and(|entries| entries.iter().any(|window| !window.dialog))
        })
    }

    pub fn guest_window_is_dialog(&self, id: &str, window: &str) -> bool {
        self.windows.lock().is_ok_and(|windows| {
            windows.get(id).is_some_and(|windows| {
                windows
                    .iter()
                    .any(|entry| entry.id == window && entry.dialog)
            })
        })
    }
}

impl Default for RegisteredStreamProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamProvider for RegisteredStreamProvider {
    fn list(&self, identity: ShellIdentity) -> Result<Vec<StreamDescriptor>, StreamProviderError> {
        let mut result: Vec<_> = self
            .sessions
            .read()
            .map_err(|_| StreamProviderError::Unavailable)?
            .values()
            .filter(|session| session.owner.user_id == identity.user_id)
            .map(|session| StreamDescriptor {
                id: session.id.clone(),
                title: session.title.clone(),
            })
            .collect();
        result.sort_by(|a, b| a.title.cmp(&b.title).then(a.id.cmp(&b.id)));
        Ok(result)
    }

    fn resolve(
        &self,
        identity: ShellIdentity,
        id: &str,
    ) -> Result<Option<StreamEndpoint>, StreamProviderError> {
        Ok(self
            .sessions
            .read()
            .map_err(|_| StreamProviderError::Unavailable)?
            .get(id)
            .filter(|session| session.owner.user_id == identity.user_id)
            .cloned())
    }

    fn push_intent(&self, id: &str, intent: StreamIntent) {
        if !intent.validate() {
            return;
        }
        // A late message from a session that just ended must not recreate a
        // queue for an id that no longer exists.
        if !self
            .sessions
            .read()
            .is_ok_and(|sessions| sessions.contains_key(id))
        {
            return;
        }
        let Ok(mut intents) = self.intents.lock() else {
            return;
        };
        let queue = intents.entry(id.to_owned()).or_default();
        if queue.len() >= 32 {
            queue.pop_front();
        }
        queue.push_back(intent);
    }

    fn take_intents(
        &self,
        identity: ShellIdentity,
        id: &str,
    ) -> Result<Vec<StreamIntent>, StreamProviderError> {
        let Some(endpoint) = self.resolve(identity, id)? else {
            return Ok(Vec::new());
        };
        let mut intents = self
            .intents
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?;
        let Some(queue) = intents.get_mut(id) else {
            return Ok(Vec::new());
        };
        let (deliver, retain) = queue
            .drain(..)
            .partition(|intent| intent.app != "file-picker" || identity == endpoint.owner);
        *queue = retain;
        Ok(deliver.into())
    }

    fn runtime_notifications(
        &self,
        identity: ShellIdentity,
    ) -> Result<serde_json::Value, FileError> {
        let root = self.notification_root.get().ok_or(FileError::Unavailable)?;
        self.notifications.list(root, identity.user_id)
    }

    fn remove_runtime_notification(
        &self,
        identity: ShellIdentity,
        id: uuid::Uuid,
        open: bool,
    ) -> Result<(), FileError> {
        let root = self.notification_root.get().ok_or(FileError::Unavailable)?;
        self.notifications
            .remove(root, identity.user_id, id, open, |stream| {
                self.sessions.read().is_ok_and(|sessions| {
                    sessions
                        .get(stream)
                        .is_some_and(|endpoint| endpoint.owner.user_id == identity.user_id)
                })
            })
    }

    fn runtime_subapps(
        &self,
        identity: ShellIdentity,
        stream: &str,
    ) -> Result<serde_json::Value, FileError> {
        self.file_picker_access(identity, stream)?.subapps(stream)
    }

    fn installed_subapps(
        &self,
        user: UserId,
        installation: InstallationId,
        app: &str,
    ) -> Result<serde_json::Value, FileError> {
        if let Some(path) = self.subapp_index(user, installation) {
            let saved = crate::stream_files::read_subapp_index(&path)?;
            if saved["ready"] == true {
                return Ok(saved);
            }
        }
        let entries = self
            .subapp_profiles
            .get()
            .filter(|_| rumahl_core::AppId::parse(app).is_ok())
            .map(|root| {
                crate::stream_files::read_legacy_web_apps(&root.join(app).join(user.to_string()))
            })
            .unwrap_or_default();
        Ok(serde_json::json!({"ready": !entries.is_empty(), "apps": entries}))
    }

    fn launch_runtime_subapp(
        &self,
        identity: ShellIdentity,
        stream: &str,
        app: &str,
    ) -> Result<(), FileError> {
        let result = self
            .file_picker_access(identity, stream)?
            .launch_subapp(stream, app);
        if result.is_ok() {
            self.audit_session(
                stream,
                AuditAction::AppLaunched,
                AuditOutcome::Success,
                &format!("subapp:{app}"),
            );
        }
        result
    }

    fn begin_file_share(
        &self,
        identity: ShellIdentity,
        stream: &str,
        directory: bool,
    ) -> Result<serde_json::Value, FileError> {
        self.file_picker_access(identity, stream)?
            .begin_share(stream, directory)
    }

    fn file_picker_info(
        &self,
        identity: ShellIdentity,
        stream: &str,
        request: &str,
    ) -> Result<serde_json::Value, FileError> {
        self.file_picker_access(identity, stream)?
            .picker_info(stream, request)
    }

    fn file_picker_reply(
        &self,
        identity: ShellIdentity,
        stream: &str,
        reply: PickerReply,
    ) -> Result<(), FileError> {
        let cancelled = reply.is_cancelled();
        let result =
            self.file_picker_access(identity, stream)?
                .reply(stream, identity.user_id, reply);
        let outcome = match &result {
            Ok(()) if cancelled => AuditOutcome::Denied,
            Ok(()) => AuditOutcome::Success,
            Err(_) => AuditOutcome::Failure,
        };
        let action = if outcome == AuditOutcome::Success {
            AuditAction::GrantIssued
        } else {
            AuditAction::AppFileAccess
        };
        self.audit_session(stream, action, outcome, "runtime-file-picker");
        result
    }

    fn begin_file_drag(
        &self,
        identity: ShellIdentity,
        stream: &str,
        file_id: &str,
        display: u32,
        x: f64,
        y: f64,
    ) -> Result<serde_json::Value, FileError> {
        if display > 32 || !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            return Err(FileError::Invalid);
        }
        let access = self.file_picker_access(identity, stream)?;
        let started = access.begin_drop(identity.user_id, stream, file_id)?;
        let token = started
            .get("token")
            .and_then(|value| value.as_str())
            .ok_or(FileError::Unavailable)?
            .to_owned();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let path = loop {
            match access.drop_stage(stream, &token)? {
                Some(path) => break path,
                None if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                None => {
                    access.cancel_drop(stream, &token);
                    return Err(FileError::Unavailable);
                }
            }
        };
        let directory = started
            .get("directory")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let message = serde_json::json!({
            "type": "drag_begin",
            "token": token,
            "path": path,
            "directory": directory,
            "display": display,
            "x": x,
            "y": y,
            "actions": "copyMove",
        });
        if self.send_host_message(stream, &message).is_err() {
            access.cancel_drop(stream, &token);
            return Err(FileError::Unavailable);
        }
        Ok(serde_json::json!({
            "token": token,
            "name": started.get("name").cloned().unwrap_or(serde_json::Value::Null),
            "directory": directory,
        }))
    }

    fn move_file_drag(
        &self,
        identity: ShellIdentity,
        stream: &str,
        token: &str,
        x: f64,
        y: f64,
    ) -> Result<serde_json::Value, FileError> {
        if token.len() != 32
            || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err(FileError::Invalid);
        }
        let access = self.file_picker_access(identity, stream)?;
        let _ = access.drop_snapshot(stream, token)?;
        self.send_host_message(
            stream,
            &serde_json::json!({"type": "drag_move", "token": token, "x": x, "y": y}),
        )
        .map_err(|_| FileError::Unavailable)?;
        access.drop_snapshot(stream, token)
    }

    fn drop_file_drag(
        &self,
        identity: ShellIdentity,
        stream: &str,
        token: &str,
        x: f64,
        y: f64,
    ) -> Result<serde_json::Value, FileError> {
        if token.len() != 32
            || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err(FileError::Invalid);
        }
        let access = self.file_picker_access(identity, stream)?;
        let _ = access.drop_snapshot(stream, token)?;
        if self
            .send_host_message(
                stream,
                &serde_json::json!({"type": "drag_move", "token": token, "x": x, "y": y}),
            )
            .is_err()
        {
            access.cancel_drop(stream, token);
            return Err(FileError::Unavailable);
        }
        if self
            .send_host_message(
                stream,
                &serde_json::json!({"type": "drag_drop", "token": token}),
            )
            .is_err()
        {
            access.cancel_drop(stream, token);
            return Err(FileError::Unavailable);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
        loop {
            if let Some(result) = access.finalize_drop(stream, token)? {
                let accepted = result
                    .get("accepted")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                self.audit_session(
                    stream,
                    if accepted {
                        AuditAction::GrantIssued
                    } else {
                        AuditAction::AppFileAccess
                    },
                    if accepted {
                        AuditOutcome::Success
                    } else {
                        AuditOutcome::Denied
                    },
                    "runtime-file-drag",
                );
                return Ok(result);
            }
            if std::time::Instant::now() >= deadline {
                access.cancel_drop(stream, token);
                let _ = self.send_host_message(
                    stream,
                    &serde_json::json!({"type": "drag_cancel", "token": token}),
                );
                self.audit_session(
                    stream,
                    AuditAction::AppFileAccess,
                    AuditOutcome::Denied,
                    "runtime-file-drag",
                );
                return Ok(serde_json::json!({"accepted": false, "action": "none"}));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn cancel_file_drag(
        &self,
        identity: ShellIdentity,
        stream: &str,
        token: &str,
    ) -> Result<(), FileError> {
        if token.len() != 32 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(FileError::Invalid);
        }
        let access = self.file_picker_access(identity, stream)?;
        if access.cancel_drop(stream, token) {
            let _ = self.send_host_message(
                stream,
                &serde_json::json!({"type": "drag_cancel", "token": token}),
            );
        }
        Ok(())
    }

    fn guest_drag_event(&self, stream: &str, event: &serde_json::Value) {
        RegisteredStreamProvider::guest_drag_event(self, stream, event);
    }

    fn push_window_event(&self, id: &str, event: StreamWindowEvent) {
        if !event.validate()
            || !self
                .sessions
                .read()
                .is_ok_and(|sessions| sessions.contains_key(id))
        {
            return;
        }
        let Ok(mut events) = self.window_events.lock() else {
            return;
        };
        let queue = events.entry(id.to_owned()).or_default();
        if queue.pending.len() >= 64 {
            queue.pending.pop_front();
        }
        let _ = queue.live.send(event.clone());
        queue.pending.push_back(event);
    }

    fn subscribe_window_events(
        &self,
        identity: ShellIdentity,
        id: &str,
    ) -> Result<tokio::sync::broadcast::Receiver<StreamWindowEvent>, StreamProviderError> {
        if self.resolve(identity, id)?.is_none() {
            return Err(StreamProviderError::NotFound);
        }
        Ok(self
            .window_events
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?
            .entry(id.to_owned())
            .or_default()
            .live
            .subscribe())
    }

    fn take_window_events(
        &self,
        identity: ShellIdentity,
        id: &str,
        display: Option<u32>,
    ) -> Result<Vec<StreamWindowEvent>, StreamProviderError> {
        if self.resolve(identity, id)?.is_none() {
            return Ok(Vec::new());
        }
        let mut events = self
            .window_events
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?;
        let Some(queue) = events.get_mut(id) else {
            return Ok(Vec::new());
        };
        let mut selected = Vec::new();
        let mut remaining = VecDeque::new();
        for event in queue.pending.drain(..) {
            let matches = display.is_none_or(|wanted| event.display.unwrap_or(0) == wanted);
            if matches {
                selected.push(event);
            } else {
                remaining.push_back(event);
            }
        }
        queue.pending = remaining;
        Ok(selected)
    }

    fn windows_snapshot(
        &self,
        identity: ShellIdentity,
        id: &str,
    ) -> Result<Vec<StreamWindowInfo>, StreamProviderError> {
        if self.resolve(identity, id)?.is_none() {
            return Ok(Vec::new());
        }
        Ok(self
            .windows
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?
            .get(id)
            .cloned()
            .unwrap_or_default())
    }

    fn window_action(
        &self,
        identity: ShellIdentity,
        id: &str,
        action: StreamWindowAction,
        window: &str,
    ) -> Result<(), StreamProviderError> {
        if self.resolve(identity, id)?.is_none() {
            return Err(StreamProviderError::NotFound);
        }
        if !valid_window_id(window) {
            return Err(StreamProviderError::NotFound);
        }
        let mut message = serde_json::json!({"type": action.as_str(), "id": window});
        if let StreamWindowAction::State(state) = action {
            message["state"] = serde_json::json!(state);
        }
        let message = message.to_string();
        let channel = self
            .host_actions
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?
            .get(id)
            .cloned()
            .ok_or(StreamProviderError::Unavailable)?;
        if matches!(action, StreamWindowAction::State(_)) && !channel.window_state {
            return Err(StreamProviderError::Unavailable);
        }
        if channel.sender.send(message).is_err() {
            self.remove_host_actions(id);
            return Err(StreamProviderError::Unavailable);
        }
        Ok(())
    }
}

pub struct StreamAccess {
    pub provider: Arc<dyn StreamProvider>,
    /// Every window grants its own ticket, so a session keeps the short-lived
    /// tickets still in flight instead of replacing the one before it. An asset
    /// request that started under the previous ticket therefore still resolves
    /// while its window renews.
    grants: Mutex<HashMap<(UserId, SessionId, String), Vec<BrowserGrant>>>,
}

/// How many unexpired tickets one session may hold. A shell window renews
/// every 30 seconds and a ticket lives 60, so two per window is the common
/// case; the cap only bounds a misbehaving client.
const MAX_GRANTS_PER_SESSION: usize = 16;

struct BrowserGrant {
    ticket: Zeroizing<String>,
    endpoint_token: Zeroizing<String>,
    expires: Instant,
}

impl StreamAccess {
    pub fn new(provider: Arc<dyn StreamProvider>) -> Self {
        Self {
            provider,
            grants: Mutex::new(HashMap::new()),
        }
    }

    pub fn issue(&self, identity: ShellIdentity, id: &str) -> Result<String, StreamProviderError> {
        let endpoint = self
            .provider
            .resolve(identity, id)?
            .ok_or(StreamProviderError::NotFound)?;
        let mut random = [0_u8; 32];
        rand::rng().fill_bytes(&mut random);
        let ticket = hex_token(&random);
        let mut grants = self
            .grants
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?;
        let now = Instant::now();
        grants.retain(|_, tickets| {
            tickets.retain(|grant| grant.expires > now);
            !tickets.is_empty()
        });
        let tickets = grants
            .entry((identity.user_id, identity.session_id, id.to_owned()))
            .or_default();
        if tickets.len() >= MAX_GRANTS_PER_SESSION {
            tickets.remove(0);
        }
        tickets.push(BrowserGrant {
            ticket: Zeroizing::new(ticket.clone()),
            endpoint_token: Zeroizing::new(endpoint.token().to_owned()),
            expires: now + GRANT_LIFETIME,
        });
        Ok(ticket)
    }

    pub fn authorize(
        &self,
        identity: ShellIdentity,
        id: &str,
        ticket: &str,
    ) -> Result<Option<StreamEndpoint>, StreamProviderError> {
        let endpoint = self.provider.resolve(identity, id)?;
        let grants = self
            .grants
            .lock()
            .map_err(|_| StreamProviderError::Unavailable)?;
        let now = Instant::now();
        let allowed = endpoint.as_ref().is_some_and(|current| {
            grants
                .get(&(identity.user_id, identity.session_id, id.to_owned()))
                .is_some_and(|tickets| {
                    tickets.iter().any(|grant| {
                        grant.expires > now
                            && grant.ticket.as_str() == ticket
                            && grant.endpoint_token.as_str() == current.token()
                    })
                })
        });
        Ok(endpoint.filter(|_| allowed))
    }
}

async fn provision_selkies_token(
    endpoint: &StreamEndpoint,
    master_token: &str,
) -> Result<(), StreamProviderError> {
    if master_token.len() < 32 || master_token.bytes().any(|byte| !byte.is_ascii_graphic()) {
        return Err(StreamProviderError::Unavailable);
    }
    let body = serde_json::json!({endpoint.token(): {"role": "controller", "slot": 1}});
    let encoded = serde_json::to_vec(&body).map_err(|_| StreamProviderError::Unavailable)?;
    let path = format!("/api/v1/shell/streams/{}/api/tokens", endpoint.id);
    let socket = endpoint.socket.clone();
    tokio::time::timeout(Duration::from_secs(5), async move {
        let stream = UnixStream::connect(socket)
            .await
            .map_err(|_| StreamProviderError::Unavailable)?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| StreamProviderError::Unavailable)?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("host", "localhost")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {master_token}"))
            .body(Full::new(Bytes::from(encoded)))
            .map_err(|_| StreamProviderError::Unavailable)?;
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| StreamProviderError::Unavailable)?;
        if response.status() != StatusCode::OK {
            return Err(StreamProviderError::Unavailable);
        }
        Limited::new(response.into_body(), 1024)
            .collect()
            .await
            .map_err(|_| StreamProviderError::Unavailable)?;
        Ok(())
    })
    .await
    .map_err(|_| StreamProviderError::Unavailable)?
}

pub fn frame_path(id: &str) -> String {
    format!("/api/v1/shell/streams/{id}/")
}

fn hex_token(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ReplaceableProvider(RwLock<StreamEndpoint>);

    impl StreamProvider for ReplaceableProvider {
        fn list(&self, _: ShellIdentity) -> Result<Vec<StreamDescriptor>, StreamProviderError> {
            Ok(Vec::new())
        }

        fn resolve(
            &self,
            identity: ShellIdentity,
            id: &str,
        ) -> Result<Option<StreamEndpoint>, StreamProviderError> {
            let endpoint = self
                .0
                .read()
                .map_err(|_| StreamProviderError::Unavailable)?;
            Ok((endpoint.owner == identity && endpoint.id == id).then(|| endpoint.clone()))
        }
    }

    #[test]
    fn grants_are_bound_to_user_login_and_engine_generation() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let other_login = ShellIdentity {
            user_id: owner.user_id,
            session_id: SessionId::new(),
        };
        let id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
        let socket = "/run/rumahl/streaming/app.sock";
        let endpoint = StreamEndpoint::new(id, "Firefox", owner, socket).unwrap();
        let provider = Arc::new(ReplaceableProvider(RwLock::new(endpoint)));
        let access = StreamAccess::new(provider.clone());
        let ticket = access.issue(owner, id).unwrap();
        assert!(access.authorize(owner, id, &ticket).unwrap().is_some());
        assert!(
            access
                .authorize(other_login, id, &ticket)
                .unwrap()
                .is_none()
        );
        *provider.0.write().unwrap() = StreamEndpoint::new(id, "Firefox", owner, socket).unwrap();
        assert!(access.authorize(owner, id, &ticket).unwrap().is_none());
    }

    #[test]
    fn a_renewal_does_not_invalidate_the_ticket_still_in_flight() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
        let socket = "/run/rumahl/streaming/app.sock";
        let endpoint = StreamEndpoint::new(id, "Firefox", owner, socket).unwrap();
        let provider = Arc::new(ReplaceableProvider(RwLock::new(endpoint)));
        let access = StreamAccess::new(provider);
        let first = access.issue(owner, id).unwrap();
        let second = access.issue(owner, id).unwrap();
        assert_ne!(first, second);
        assert!(
            access.authorize(owner, id, &first).unwrap().is_some(),
            "an asset request that began before the renewal keeps its ticket"
        );
        assert!(access.authorize(owner, id, &second).unwrap().is_some());
    }

    #[test]
    fn guest_intents_are_owner_scoped_and_cleared() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let other = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
        let provider = RegisteredStreamProvider::new();
        provider
            .register_endpoint(
                StreamEndpoint::new(id, "Files", owner, "/run/rumahl/streaming/app.sock").unwrap(),
            )
            .unwrap();
        provider.push_intent(id, StreamIntent::new("files"));
        provider.push_intent(id, StreamIntent::new(""));
        assert_eq!(provider.take_intents(other, id).unwrap(), Vec::new());
        assert_eq!(
            provider.take_intents(owner, id).unwrap(),
            vec![StreamIntent::new("files")]
        );
        assert_eq!(provider.take_intents(owner, id).unwrap(), Vec::new());
        provider.remove(id);
        assert_eq!(provider.take_intents(owner, id).unwrap(), Vec::new());
    }

    #[test]
    fn window_events_are_owner_scoped_and_validated() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let other = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
        let provider = RegisteredStreamProvider::new();
        provider
            .register_endpoint(
                StreamEndpoint::new(id, "Files", owner, "/run/rumahl/streaming/app.sock").unwrap(),
            )
            .unwrap();
        let event = StreamWindowEvent {
            kind: "move_started".into(),
            id: "w1".into(),
            axis: Some("both".into()),
            edges: None,
            value: None,
            x: None,
            y: None,
            display: None,
        };
        assert!(matches!(
            provider.subscribe_window_events(other, id),
            Err(StreamProviderError::NotFound)
        ));
        let mut live = provider.subscribe_window_events(owner, id).unwrap();
        let mut second_view = provider.subscribe_window_events(owner, id).unwrap();
        provider.push_window_event(id, event.clone());
        assert_eq!(live.try_recv().unwrap(), event);
        assert_eq!(second_view.try_recv().unwrap(), event);
        provider.push_window_event(
            id,
            StreamWindowEvent {
                kind: "bogus".into(),
                id: "w1".into(),
                axis: None,
                edges: None,
                value: None,
                x: None,
                y: None,
                display: None,
            },
        );
        assert!(
            provider
                .take_window_events(other, id, None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            provider.take_window_events(owner, id, None).unwrap(),
            vec![event]
        );
        assert!(
            provider
                .take_window_events(owner, id, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn windows_are_owner_scoped_and_keep_the_csd_flag() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let other = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
        let provider = RegisteredStreamProvider::new();
        provider
            .register_endpoint(
                StreamEndpoint::new(id, "Chrome", owner, "/run/rumahl/streaming/app.sock").unwrap(),
            )
            .unwrap();
        provider.set_windows(
            id,
            vec![
                StreamWindowInfo {
                    id: "w1".into(),
                    title: "Chrome".into(),
                    app_id: "google-chrome".into(),
                    app_instance: String::new(),
                    csd: true,
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 800,
                    floating: false,
                    dialog: false,
                    display: 0,
                },
                StreamWindowInfo {
                    id: "../bad".into(),
                    title: "bad".into(),
                    app_id: String::new(),
                    app_instance: String::new(),
                    csd: false,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    floating: false,
                    dialog: false,
                    display: 0,
                },
            ],
        );
        assert!(provider.windows_snapshot(other, id).unwrap().is_empty());
        let windows = provider.windows_snapshot(owner, id).unwrap();
        assert_eq!(windows.len(), 1);
        assert!(windows[0].csd);
    }

    #[test]
    fn a_second_session_of_the_same_account_shares_the_stream() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let second = ShellIdentity {
            user_id: owner.user_id,
            session_id: SessionId::new(),
        };
        let id = "0f5e0e2f-3f2c-4d1c-9a12-4f6f1c9d7e31";
        let provider = RegisteredStreamProvider::new();
        provider
            .register_endpoint(
                StreamEndpoint::new(id, "Chrome", owner, "/run/rumahl/streaming/app.sock").unwrap(),
            )
            .unwrap();
        provider.set_windows(
            id,
            vec![StreamWindowInfo {
                id: "w1".into(),
                title: "Chrome".into(),
                app_id: "google-chrome".into(),
                app_instance: String::new(),
                csd: true,
                x: 0,
                y: 0,
                width: 1280,
                height: 800,
                floating: false,
                dialog: false,
                display: 0,
            }],
        );
        assert_eq!(provider.windows_snapshot(second, id).unwrap().len(), 1);
        provider.push_window_event(
            id,
            StreamWindowEvent {
                kind: "focus_changed".into(),
                id: "w1".into(),
                axis: None,
                edges: None,
                value: None,
                x: None,
                y: None,
                display: Some(0),
            },
        );
        assert_eq!(
            provider.take_window_events(second, id, Some(0)).unwrap()[0].kind,
            "focus_changed"
        );
    }

    #[test]
    fn window_actions_are_owner_scoped_and_reach_the_guest() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let other = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let id = "7d0c5c58-6f66-4f1e-8f5f-8f2d1a7f9e21";
        let provider = RegisteredStreamProvider::new();
        provider
            .register_endpoint(
                StreamEndpoint::new(id, "Chrome", owner, "/run/rumahl/streaming/app.sock").unwrap(),
            )
            .unwrap();
        assert_eq!(
            provider.window_action(owner, id, StreamWindowAction::Focus, "w1"),
            Err(StreamProviderError::Unavailable)
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        provider.register_host_actions(id, sender.clone(), false);
        let state = StreamWindowState {
            minimized: true,
            maximized: true,
            fullscreen: false,
        };
        assert_eq!(
            provider.window_action(owner, id, StreamWindowAction::State(state), "w2"),
            Err(StreamProviderError::Unavailable)
        );
        assert!(receiver.try_recv().is_err());
        provider.register_host_actions(id, sender, true);
        assert_eq!(
            provider.window_action(owner, id, StreamWindowAction::Focus, "w1"),
            Ok(())
        );
        assert_eq!(receiver.recv().unwrap(), r#"{"id":"w1","type":"focus"}"#);
        assert_eq!(
            provider.window_action(owner, id, StreamWindowAction::Close, "w2"),
            Ok(())
        );
        assert_eq!(receiver.recv().unwrap(), r#"{"id":"w2","type":"close"}"#);
        assert_eq!(
            provider.window_action(owner, id, StreamWindowAction::State(state), "w2"),
            Ok(())
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&receiver.recv().unwrap()).unwrap(),
            serde_json::json!({"id": "w2", "type": "state", "state": state})
        );
        assert_eq!(
            provider.window_action(other, id, StreamWindowAction::Focus, "w1"),
            Err(StreamProviderError::NotFound)
        );
        assert_eq!(
            provider.window_action(owner, id, StreamWindowAction::Focus, "../bad"),
            Err(StreamProviderError::NotFound)
        );
    }

    #[test]
    fn stream_window_action_requires_state_only_for_state_commands() {
        assert_eq!(
            StreamWindowAction::parse("focus", None),
            Some(StreamWindowAction::Focus)
        );
        assert_eq!(
            StreamWindowAction::parse("close", None),
            Some(StreamWindowAction::Close)
        );
        assert_eq!(StreamWindowAction::parse("state", None), None);
        let state = StreamWindowState {
            minimized: true,
            maximized: false,
            fullscreen: false,
        };
        assert_eq!(
            StreamWindowAction::parse("state", Some(state)),
            Some(StreamWindowAction::State(state))
        );
        assert_eq!(StreamWindowAction::parse("close", Some(state)), None);
    }

    #[test]
    fn primary_window_skips_dialogs() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        let id = "1b3cbe47-2c55-4b6d-9a4b-1f7f1c2f7b3a";
        let provider = RegisteredStreamProvider::new();
        provider
            .register_endpoint(
                StreamEndpoint::new(id, "Chrome", owner, "/run/rumahl/streaming/app.sock").unwrap(),
            )
            .unwrap();
        provider.set_windows(
            id,
            vec![
                StreamWindowInfo {
                    id: "w1".into(),
                    title: "Terms".into(),
                    app_id: String::new(),
                    app_instance: String::new(),
                    csd: false,
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                    floating: true,
                    dialog: true,
                    display: 0,
                },
                StreamWindowInfo {
                    id: "w2".into(),
                    title: "Chrome".into(),
                    app_id: "google-chrome".into(),
                    app_instance: String::new(),
                    csd: true,
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 800,
                    floating: true,
                    dialog: false,
                    display: 0,
                },
            ],
        );
        assert_eq!(provider.primary_window(id), Some("w2".to_owned()));
    }

    #[test]
    fn state_events_require_a_boolean_value() {
        let mut event = StreamWindowEvent {
            kind: "minimize".into(),
            id: "w1".into(),
            axis: None,
            edges: None,
            value: None,
            x: None,
            y: None,
            display: None,
        };
        assert!(!event.validate());
        event.value = Some(true);
        assert!(event.validate());
        event.kind = "move_started".into();
        assert!(event.validate());
        event.kind = "toggle_maximize".into();
        assert!(event.validate());
    }

    #[test]
    fn window_menu_requires_a_normalized_position() {
        let mut event = StreamWindowEvent {
            kind: "window_menu".into(),
            id: "w1".into(),
            axis: None,
            edges: None,
            value: None,
            x: None,
            y: None,
            display: None,
        };
        assert!(!event.validate());
        event.x = Some(0.94);
        assert!(!event.validate());
        event.y = Some(0.03);
        assert!(event.validate());
        event.x = Some(1.2);
        assert!(!event.validate());
    }

    #[test]
    fn endpoint_rejects_noncanonical_id_and_relative_socket() {
        let owner = ShellIdentity {
            user_id: rumahl_core::UserId::new(),
            session_id: SessionId::new(),
        };
        assert!(StreamEndpoint::new("not-a-uuid", "Firefox", owner, "/run/app.sock").is_err());
        assert!(
            StreamEndpoint::new(
                "4485f47e-a1cd-4b7b-a7c2-203086be13f5",
                "Firefox",
                owner,
                "app.sock"
            )
            .is_err()
        );
    }
}
