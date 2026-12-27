//! Development supervisor for one isolated Selkies session per streamed app.
//!
//! The production path is the same shape: a trusted supervisor starts one
//! bounded worker, waits for its private socket, provisions a session token and
//! publishes only the opaque endpoint to the gateway. This implementation is
//! deliberately configured by environment variables so it can run without a
//! container runtime on a development machine.

use std::collections::HashMap;
use std::env;
use std::error::Error;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rand::RngCore;
use rumahl_core::{AuditAction, AuditOutcome, InstallationId};
use rumahl_platform_web::{
    RegisteredStreamProvider, ShellIdentity, StreamEndpoint, StreamEndpointError, StreamIntent,
    StreamProfile, StreamProvider, StreamProviderError, StreamSession, StreamWindowEvent,
    StreamWindowInfo,
};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);
const STARTUP_POLL: Duration = Duration::from_millis(50);
const TOKEN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct LocalStreamSupervisorConfig {
    engine: PathBuf,
    session_command: String,
    runtime_root: PathBuf,
    state_root: PathBuf,
    host_display: Option<String>,
    wayland: bool,
    max_frame_rate: u8,
    max_sessions_per_user: usize,
}

#[derive(Debug)]
pub enum StreamSupervisorError {
    Disabled,
    State,
    Io(io::Error),
    Spawn(io::Error),
    EngineExited(Option<i32>),
    StartupTimeout,
    Endpoint(StreamEndpointError),
    TokenRejected(String),
    Provider(StreamProviderError),
    TooManySessions,
}

impl fmt::Display for StreamSupervisorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => write!(f, "stream supervisor is disabled"),
            Self::State => write!(f, "stream supervisor state is unavailable"),
            Self::Io(error) => write!(f, "stream session filesystem failed: {error}"),
            Self::Spawn(error) => write!(f, "stream engine could not start: {error}"),
            Self::EngineExited(status) => {
                write!(f, "stream engine exited during startup ({status:?})")
            }
            Self::StartupTimeout => write!(f, "stream engine did not open its socket"),
            Self::Endpoint(error) => write!(f, "stream endpoint is invalid: {error:?}"),
            Self::TokenRejected(status) => {
                write!(f, "stream engine rejected the session token: {status}")
            }
            Self::Provider(error) => write!(f, "stream provider rejected the session: {error:?}"),
            Self::TooManySessions => write!(f, "the user already has the maximum open streams"),
        }
    }
}

impl Error for StreamSupervisorError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) | Self::Spawn(error) => Some(error),
            _ => None,
        }
    }
}

struct ManagedSession {
    id: String,
    identity: ShellIdentity,
    installation: InstallationId,
    startup_subapp: Option<String>,
    started_at: std::time::Instant,
    child: Child,
    runtime: PathBuf,
    bridge: Arc<AtomicBool>,
    /// The session's coTURN process, if the platform runs one. Kept alive for
    /// the session; dropping it stops the relay.
    #[allow(dead_code)]
    turn: SessionTurn,
    /// The guest reported that the app window closed; stop the engine even if
    /// Selkies would otherwise restart the session command.
    close: Arc<AtomicU8>,
    /// The installation held `com.rumahl.os.background`: closing the display
    /// window leaves the engine and app process running without a stream.
    background: Arc<AtomicBool>,
}

/// The TURN endpoint the engine and its pages share, plus the local process
/// that serves it. A relay has to be reachable from the browser, so the local
/// process advertises an address discovered on this host; an external TURN
/// service can be supplied instead.
#[derive(Clone)]
struct TurnConfig {
    host: String,
    port: u16,
    username: String,
    password: String,
}

struct SessionTurn {
    config: Option<TurnConfig>,
    child: Option<Child>,
}

impl SessionTurn {
    fn none() -> SessionTurn {
        SessionTurn {
            config: None,
            child: None,
        }
    }
}

impl Drop for SessionTurn {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub struct LocalStreamSupervisor {
    config: LocalStreamSupervisorConfig,
    provider: Arc<RegisteredStreamProvider>,
    sessions: Arc<Mutex<HashMap<String, ManagedSession>>>,
    lifecycle: Mutex<()>,
}

impl LocalStreamSupervisor {
    /// Builds a supervisor only when a trusted engine binary is configured. A
    /// missing or non-absolute path leaves the normal fail-closed launch path.
    pub fn from_env(provider: Arc<RegisteredStreamProvider>) -> Option<Arc<Self>> {
        let engine = env::var_os("RUMAHL_STREAM_ENGINE").map(PathBuf::from)?;
        if !engine.is_absolute() || !engine.is_file() {
            return None;
        }
        // A Unix socket path is limited to roughly 108 bytes. Keep the runtime
        // root short even when the OS state directory is deeply nested.
        let runtime_root = env::var_os("RUMAHL_STREAM_RUNTIME_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| env::temp_dir().join("rumahl-streaming"));
        if !runtime_root.is_absolute() {
            return None;
        }
        // App/profile state must outlive a session. The production platform
        // points this at the installation's data root; the default keeps it
        // beside the runtime root for local development.
        // Upstream installs and the supervisor share one persistent app state
        // root. Production deployments set RUMAHL_STATE_DIR (/var/lib/rumahl),
        // so keep the default there instead of the disposable runtime root.
        let state_root = env::var_os("RUMAHL_STREAM_STATE_ROOT")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("RUMAHL_STATE_DIR")
                    .map(|dir| PathBuf::from(dir).join("streaming-state"))
            })
            .unwrap_or_else(|| runtime_root.join("state"));
        if !state_root.is_absolute() {
            return None;
        }
        // When set, the session runs our own guest compositor (for example
        // sway) and Selkies only captures its output. The external compositor
        // owns decorations, SSD/CSD and window policy.
        let host_display = env::var("RUMAHL_STREAM_HOST_DISPLAY")
            .ok()
            .filter(|value| !value.trim().is_empty());
        let session_command = env::var("RUMAHL_STREAM_SESSION_COMMAND")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "sleep 3600".to_owned());
        let wayland = env::var("RUMAHL_STREAM_WAYLAND")
            .map(|value| value != "false")
            .unwrap_or(true);
        let max_frame_rate = env::var("RUMAHL_STREAM_MAX_FPS")
            .ok()
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|value| (1..=120).contains(value))
            .unwrap_or(60);
        let max_sessions_per_user = env::var("RUMAHL_STREAM_MAX_SESSIONS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|value| (1..=16).contains(value))
            .unwrap_or(4);
        Some(Arc::new(Self {
            config: LocalStreamSupervisorConfig {
                engine,
                session_command,
                runtime_root,
                state_root,
                host_display,
                wayland,
                max_frame_rate,
                max_sessions_per_user,
            },
            provider,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            lifecycle: Mutex::new(()),
        }))
    }

    pub fn start(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        title: &str,
        profile: &StreamProfile,
        previous: Option<&str>,
    ) -> Result<StreamSession, StreamSupervisorError> {
        let _lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| StreamSupervisorError::State)?;
        // One engine session per app installation and account. Every device,
        // tab or later login of that account attaches to it; the engine streams
        // to all of its pages at once (sharing) instead of one killing another.
        {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| StreamSupervisorError::State)?;
            let mut stale = Vec::new();
            for (id, session) in sessions.iter_mut() {
                if session.installation != installation
                    || session.identity.user_id != identity.user_id
                {
                    continue;
                }
                if matches!(session.child.try_wait(), Ok(None)) {
                    session
                        .background
                        .store(profile.background, Ordering::Relaxed);
                    if profile.background {
                        session.close.store(0, Ordering::Relaxed);
                    }
                    return Ok(StreamSession {
                        id: id.clone(),
                        title: title.to_owned(),
                        guest_chrome: profile.guest_chrome,
                        window_bridge: profile.guest_chrome || self.config.host_display.is_some(),
                        subapp_started: profile.startup_subapp.is_some()
                            && profile.startup_subapp == session.startup_subapp
                            && session.started_at.elapsed() < Duration::from_secs(20),
                    });
                }
                stale.push(id.clone());
            }
            let removed = stale
                .into_iter()
                .filter_map(|id| sessions.remove(&id))
                .collect::<Vec<_>>();
            drop(sessions);
            for session in removed {
                self.cleanup(session);
            }
        }
        if let Some(previous) = previous {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| StreamSupervisorError::State)?;
            let reusable = sessions.get_mut(previous).is_some_and(|session| {
                if session.identity.user_id != identity.user_id
                    || session.installation != installation
                    || !matches!(session.child.try_wait(), Ok(None))
                {
                    return false;
                }
                session
                    .background
                    .store(profile.background, Ordering::Relaxed);
                if profile.background {
                    session.close.store(0, Ordering::Relaxed);
                }
                true
            });
            if reusable {
                return Ok(StreamSession {
                    id: previous.to_owned(),
                    title: title.to_owned(),
                    guest_chrome: profile.guest_chrome,
                    window_bridge: profile.guest_chrome || self.config.host_display.is_some(),
                    subapp_started: false,
                });
            }
            if let Some(session) = sessions.remove(previous) {
                drop(sessions);
                self.cleanup(session);
            }
        }

        {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| StreamSupervisorError::State)?;
            if sessions
                .values()
                .filter(|session| session.identity == identity)
                .count()
                >= self.config.max_sessions_per_user
            {
                return Err(StreamSupervisorError::TooManySessions);
            }
        }

        let id = InstallationId::new().to_string();
        let runtime = self.config.runtime_root.join(&id);
        prepare_runtime(&self.config.runtime_root, &runtime)?;
        let state = prepare_state(&self.config.state_root, installation)?;
        let upstream_app = upstream_app(&state);
        let socket = runtime.join("stream.sock");
        let bridge_socket = runtime.join("bridge.sock");
        let bridge_token = random_token();
        // The supervisor owns the bridge listener. The VM adapter forwards it
        // into the guest with a remote forward, so the compositor connects to
        // the same path the host is listening on.
        let bridge_listener =
            UnixListener::bind(&bridge_socket).map_err(StreamSupervisorError::Io)?;
        bridge_listener
            .set_nonblocking(true)
            .map_err(StreamSupervisorError::Io)?;
        let master_token = random_token();
        let initial_frame_rate = profile
            .frame_rate
            .filter(|rate| (1..=self.config.max_frame_rate).contains(rate))
            .unwrap_or_else(|| 30.min(self.config.max_frame_rate));

        // Keep the log outside the session runtime directory: `selkies session`
        // empties that directory at startup.
        let log_path = self.config.runtime_root.join(format!("{id}.log"));
        let log = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&log_path)
            .map_err(StreamSupervisorError::Io)?;
        let log_error = log.try_clone().map_err(StreamSupervisorError::Io)?;
        let turn = start_session_turn(&runtime);

        let mut command = Command::new(&self.config.engine);
        command
            .arg("session")
            .arg("--runtime-dir")
            .arg(&runtime)
            .arg("--session")
            .arg(&self.config.session_command)
            .arg("--enable-basic-auth=false")
            .arg("--unix-socket")
            .arg(&socket)
            .arg("--subfolder")
            .arg(format!("/api/v1/shell/streams/{id}"))
            .arg("--framerate")
            .arg(format!(
                "{initial_frame_rate},1-{}",
                self.config.max_frame_rate
            ))
            .arg("--audio-enabled=false")
            .arg("--microphone-enabled=false")
            .arg("--webcam-enabled=false")
            .arg("--gamepad-enabled=false")
            .arg("--enable-clipboard=true")
            .arg("--file-transfers=none")
            .arg("--printing-enabled=false")
            .arg("--command-enabled=false")
            .arg("--enable-sharing=true")
            .arg("--enable-dual-mode=false");
        // Serve both transports at once. Each page picks WebRTC when the
        // engine and its network allow it, and falls back to WebSockets
        // without interrupting the other devices on the account. An operator
        // can pin one transport while validating a new engine image.
        if std::env::var("RUMAHL_STREAM_CONCURRENT").map_or(true, |value| value != "0") {
            command.arg("--concurrent-transports=true");
        }
        if let Ok(mode) = std::env::var("RUMAHL_STREAM_MODE")
            && (mode == "webrtc" || mode == "websockets")
        {
            command.arg("--mode").arg(mode);
        }
        if let Some(turn) = turn.config.as_ref() {
            command
                .arg("--turn-host")
                .arg(&turn.host)
                .arg("--turn-port")
                .arg(turn.port.to_string())
                .arg("--turn-username")
                .arg(&turn.username)
                .arg("--turn-password")
                .arg(&turn.password)
                .arg("--turn-protocol")
                .arg("udp");
        } else if !matches!(
            std::env::var("RUMAHL_STREAM_TURN").as_deref(),
            Ok("adapter")
        ) {
            // No relay is available: do not let the engine fall back to its
            // public default and carry a desktop through a third party.
            command
                .arg("--turn-host")
                .arg("")
                .arg("--stun-host")
                .arg("");
        }
        if let Some(display) = &self.config.host_display {
            // Capture our guest compositor instead of the engine's built-in
            // one. Its window manager owns decorations and the window bridge.
            // The external compositor has a fixed output; lock the engine to the
            // same size instead of waiting for a client-driven resize it cannot
            // apply.
            command.arg("--wayland-host-display").arg(display);
            // The guest compositor can expose a second output; Selkies captures
            // it as the secondary display for a second app window.
            command.arg("--second-screen");
            // The engine follows the browser size: the guest output and the
            // OS window stay 1:1, with no letterboxing. A fixed-size engine or
            // a compositor that cannot resize its output sets
            // RUMAHL_STREAM_FIXED_DISPLAY=1 to lock 1280x800 instead.
            if std::env::var("RUMAHL_STREAM_FIXED_DISPLAY").as_deref() == Ok("1") {
                command
                    .arg("--manual-resolution")
                    .arg("--manual-width")
                    .arg("1280")
                    .arg("--manual-height")
                    .arg("800");
            }
            command
                // The guest compositor runs the app alone; lock the choice so
                // a desktop saved in the persistent profile cannot reopen a
                // panel behind the streamed app.
                .arg("--desktop=false|locked");
        } else {
            // Manage the app's toplevels inside the capture compositor. The
            // app-only mode needs the window manager explicitly; without it the
            // compositor has no policy that maps the application's window.
            command
                .arg("--wm")
                // A streamed app is presented as that app, not as an extra
                // desktop with its own panel and launcher behind it. Lock the
                // choice against the profile's saved session switch.
                .arg("--desktop=false|locked");
        }
        command
            .env("SELKIES_MASTER_TOKEN", &master_token)
            // Persistent per-installation profile/state. The dev VM adapter
            // mounts it into the container; the production engine uses it as
            // the app's data mount.
            .env("RUMAHL_STREAM_STATE_DIR", &state)
            .env("RUMAHL_STREAM_USER_ID", identity.user_id.to_string())
            // The installed app's chosen target entrypoint. The dev VM adapter
            // maps it to a container command; production resolves the signed
            // container artifact instead.
            .env("RUMAHL_STREAM_APP_ENTRYPOINT", &profile.app_entrypoint)
            // The chosen OS home folder for the app's Downloads path.
            .env(
                "RUMAHL_STREAM_DOWNLOADS_DIR",
                profile.downloads_dir.as_deref().unwrap_or("Downloads"),
            )
            // Private guest-to-host channel for window state and host-bound
            // intents (for example "open the native Files app"). The VM adapter
            // forwards this socket; the guest agent receives the same token.
            .env("RUMAHL_STREAM_BRIDGE_SOCKET", &bridge_socket)
            .env("RUMAHL_BRIDGE_TOKEN", &bridge_token)
            .env(
                "RUMAHL_STREAM_FILE_PORTAL",
                if self.provider.file_picker_enabled() {
                    "1"
                } else {
                    "0"
                },
            )
            .env(
                "RUMAHL_STREAM_SUBAPP",
                profile.startup_subapp.as_deref().unwrap_or_default(),
            )
            // The Shell owns the presentation; start the display stream on
            // connect instead of leaving the engine's own play overlay up.
            .env("SELKIES_VIDEO_ON_START", "true")
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_error));
        if let Some((app, executable)) = &upstream_app {
            command
                .env("RUMAHL_STREAM_APP_DIR", app)
                .env("RUMAHL_STREAM_APP_EXECUTABLE", executable);
        }
        if let Some(app_id) = profile.app_id.as_deref() {
            command.env("RUMAHL_STREAM_APP_ID", app_id);
        }
        if self.config.host_display.is_none() {
            // Follow the OS window size. The engine resizes its compositor and
            // the remote application reflows, and its own canvas transform keeps
            // pointer coordinates exact. An external compositor owns its output
            // size instead, so the Shell letterboxes the fixed guest display.
            command.env("SELKIES_ENABLE_RESIZE", "true");
        }
        if self.config.wayland {
            command.env("SELKIES_WAYLAND", "true");
        }
        command.process_group(0);
        // Ask the kernel to terminate the session process if the platform
        // service dies without running normal shutdown code.
        // SAFETY: pre_exec runs after fork in the child; prctl is async-signal-safe.
        unsafe {
            command.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().map_err(StreamSupervisorError::Spawn)?;

        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if socket_ready(&socket) {
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                eprintln!(
                    "rumahl stream engine exited during startup ({status:?}):\n{}",
                    log_tail(&log_path)
                );
                kill(&mut child);
                remove_session_files(&runtime, &log_path);
                return Err(StreamSupervisorError::EngineExited(status.code()));
            }
            if Instant::now() >= deadline {
                eprintln!(
                    "rumahl stream engine did not open its socket:\n{}",
                    log_tail(&log_path)
                );
                kill(&mut child);
                remove_session_files(&runtime, &log_path);
                return Err(StreamSupervisorError::StartupTimeout);
            }
            std::thread::sleep(STARTUP_POLL);
        }

        let endpoint = StreamEndpoint::new(&id, title, identity, &socket)
            .map_err(StreamSupervisorError::Endpoint)?
            .for_installation(installation, profile.app_id.as_deref());
        if let Err(error) = provision_token(&socket, &master_token, &id, endpoint.token()) {
            kill(&mut child);
            remove_session_files(&runtime, &log_path);
            return Err(error);
        }
        if let Err(error) = self.provider.register_endpoint(endpoint) {
            kill(&mut child);
            remove_session_files(&runtime, &log_path);
            return Err(StreamSupervisorError::Provider(error));
        }
        let bridge = Arc::new(AtomicBool::new(false));
        let close = Arc::new(AtomicU8::new(0));
        let background = Arc::new(AtomicBool::new(profile.background));
        let audit_target = profile
            .startup_subapp
            .as_deref()
            .map(|subapp| format!("subapp:{subapp}"));
        self.provider.audit_session(
            &id,
            AuditAction::AppRuntimeStarted,
            AuditOutcome::Success,
            audit_target.as_deref().unwrap_or(title),
        );
        spawn_bridge_listener(
            bridge_listener,
            bridge_token,
            id.clone(),
            self.provider.clone(),
            bridge.clone(),
            close.clone(),
            background.clone(),
        );

        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| StreamSupervisorError::State)?;
        sessions.insert(
            id.clone(),
            ManagedSession {
                startup_subapp: profile.startup_subapp.clone(),
                started_at: std::time::Instant::now(),
                id: id.clone(),
                identity,
                installation,
                child,
                runtime,
                bridge,
                turn,
                close,
                background,
            },
        );
        drop(sessions);

        // The app can exit through its own UI, a shortcut or a crash. Watch
        // the engine process and report the close to the Shell, which owns the
        // OS window, instead of leaving a dead stream behind.
        let monitor_sessions = self.sessions.clone();
        let monitor_provider = self.provider.clone();
        let monitor_runtime_root = self.config.runtime_root.clone();
        let monitor_id = id.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let (exit_failed, close_status, background) = {
                    let Ok(mut sessions) = monitor_sessions.lock() else {
                        return;
                    };
                    match sessions.get_mut(&monitor_id) {
                        Some(session) => (
                            match session.child.try_wait() {
                                Ok(Some(status)) => Some(!status.success()),
                                Ok(None) => None,
                                Err(_) => Some(true),
                            },
                            session.close.load(Ordering::Relaxed),
                            session.background.load(Ordering::Relaxed),
                        ),
                        None => return,
                    }
                };
                // A background-authorized app stays alive without its display
                // window. Status 3/2 means the app command itself exited (clean
                // or failed), which always ends the session; status 1 is only
                // the windowless display teardown.
                if exit_failed.is_none() && (close_status == 0 || (close_status == 1 && background))
                {
                    continue;
                }
                let failed = close_status == 2 || (close_status == 0 && exit_failed == Some(true));
                if failed {
                    monitor_provider.audit_session(
                        &monitor_id,
                        AuditAction::AppCrashed,
                        AuditOutcome::Failure,
                        audit_target.as_deref().unwrap_or("linux-runtime"),
                    );
                } else {
                    monitor_provider.audit_session(
                        &monitor_id,
                        AuditAction::AppRuntimeStopped,
                        AuditOutcome::Success,
                        audit_target.as_deref().unwrap_or("linux-runtime"),
                    );
                }
                if let Some(window) = monitor_provider.primary_window(&monitor_id) {
                    monitor_provider.push_window_event(
                        &monitor_id,
                        StreamWindowEvent {
                            kind: "window_closed".into(),
                            id: window,
                            axis: None,
                            edges: None,
                            value: None,
                            x: None,
                            y: None,
                            display: Some(0),
                        },
                    );
                }
                // Let the Shell drain the close event before the provider drops
                // its queues.
                std::thread::sleep(Duration::from_secs(3));
                let session = monitor_sessions
                    .lock()
                    .ok()
                    .and_then(|mut sessions| sessions.remove(&monitor_id));
                if let Some(mut session) = session {
                    session.bridge.store(true, Ordering::Relaxed);
                    kill(&mut session.child);
                    monitor_provider.remove(&monitor_id);
                    let log = monitor_runtime_root.join(format!("{monitor_id}.log"));
                    remove_session_files(&session.runtime, &log);
                }
                return;
            }
        });

        Ok(StreamSession {
            id,
            title: title.to_owned(),
            guest_chrome: profile.guest_chrome,
            window_bridge: profile.guest_chrome || self.config.host_display.is_some(),
            subapp_started: profile.startup_subapp.is_some(),
        })
    }

    pub fn stop(&self, id: &str) -> bool {
        let Ok(_lifecycle) = self.lifecycle.lock() else {
            return false;
        };
        let session = self
            .sessions
            .lock()
            .ok()
            .and_then(|mut sessions| sessions.remove(id));
        if let Some(session) = session {
            self.provider.audit_session(
                id,
                AuditAction::AppRuntimeStopped,
                AuditOutcome::Success,
                "linux-runtime",
            );
            self.cleanup(session);
            true
        } else {
            false
        }
    }

    /// Stops the session for one installation (the folder choice changed).
    pub fn stop_installation(
        &self,
        identity: &ShellIdentity,
        installation: InstallationId,
    ) -> bool {
        let Ok(_lifecycle) = self.lifecycle.lock() else {
            return false;
        };
        let session = self.sessions.lock().ok().and_then(|mut sessions| {
            let id = sessions
                .iter()
                .find(|(_, session)| {
                    session.identity == *identity && session.installation == installation
                })
                .map(|(id, _)| id.clone());
            id.and_then(|id| sessions.remove(&id))
        });
        if let Some(session) = session {
            self.cleanup(session);
            true
        } else {
            false
        }
    }

    /// Recovery-only: stops every live session for one installation without
    /// needing a valid account session identity.
    pub fn stop_installation_any(&self, installation: InstallationId) -> bool {
        let Ok(_lifecycle) = self.lifecycle.lock() else {
            return false;
        };
        let sessions = self
            .sessions
            .lock()
            .ok()
            .map(|mut sessions| {
                let ids: Vec<String> = sessions
                    .iter()
                    .filter(|(_, session)| session.installation == installation)
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.into_iter()
                    .filter_map(|id| sessions.remove(&id))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let stopped = !sessions.is_empty();
        for session in sessions {
            self.cleanup(session);
        }
        stopped
    }

    /// Updates the live background authorization of this user's session for
    /// one installation. Enabling it cancels a pending windowless shutdown;
    /// revoking it ends a windowless session like a normal close.
    pub fn set_background(
        &self,
        identity: &ShellIdentity,
        installation: InstallationId,
        enabled: bool,
    ) {
        let Ok(_lifecycle) = self.lifecycle.lock() else {
            return;
        };
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        for session in sessions.values_mut() {
            if session.identity.user_id != identity.user_id || session.installation != installation
            {
                continue;
            }
            session.background.store(enabled, Ordering::Relaxed);
            if enabled {
                session.close.store(0, Ordering::Relaxed);
            } else if !self.provider.has_windows(&session.id) {
                session.close.store(1, Ordering::Relaxed);
            }
        }
    }

    fn cleanup(&self, mut session: ManagedSession) {
        session.bridge.store(true, Ordering::Relaxed);
        kill(&mut session.child);
        self.provider.remove(&session.id);
        let log = self.config.runtime_root.join(format!("{}.log", session.id));
        remove_session_files(&session.runtime, &log);
    }
}

impl Drop for LocalStreamSupervisor {
    fn drop(&mut self) {
        let sessions = self
            .sessions
            .lock()
            .map(|mut sessions| {
                sessions
                    .drain()
                    .map(|(_, session)| session)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for mut session in sessions {
            session.bridge.store(true, Ordering::Relaxed);
            kill(&mut session.child);
            self.provider.remove(&session.id);
            let _ = fs::remove_dir_all(&session.runtime);
        }
    }
}

fn remove_session_files(runtime: &Path, log: &Path) {
    let _ = fs::remove_dir_all(runtime);
    let _ = fs::remove_file(log);
    let _ = fs::remove_file(runtime.with_extension("turn.log"));
    let _ = fs::remove_file(runtime.with_extension("turn.db"));
}

fn prepare_runtime(root: &Path, runtime: &Path) -> Result<(), StreamSupervisorError> {
    fs::create_dir_all(root).map_err(StreamSupervisorError::Io)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))
        .map_err(StreamSupervisorError::Io)?;
    fs::create_dir(runtime).map_err(StreamSupervisorError::Io)?;
    fs::set_permissions(runtime, fs::Permissions::from_mode(0o700))
        .map_err(StreamSupervisorError::Io)
}

/// Creates the persistent data directory for one installation. It is not
/// removed with the session: profiles, open tabs and app data survive a
/// reconnect or a full engine restart.
fn prepare_state(
    root: &Path,
    installation: InstallationId,
) -> Result<PathBuf, StreamSupervisorError> {
    fs::create_dir_all(root).map_err(StreamSupervisorError::Io)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))
        .map_err(StreamSupervisorError::Io)?;
    let state = root.join(installation.to_string());
    fs::create_dir_all(&state).map_err(StreamSupervisorError::Io)?;
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700))
        .map_err(StreamSupervisorError::Io)?;
    Ok(state)
}

/// The app directory of an upstream installation, when the package installer
/// has already materialized its rootfs. The supervisor only reads the declared
/// executable; the helper script remains the owner of vendor verification.
fn upstream_app(state: &Path) -> Option<(PathBuf, String)> {
    let app = state.join("app");
    let text = fs::read_to_string(app.join("upstream.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let executable = value.get("executable")?.as_str()?.to_owned();
    if !app.join("rootfs").join(&executable).is_file() {
        return None;
    }
    Some((app, executable))
}

fn socket_ready(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|metadata| metadata.file_type().is_socket())
}

fn log_tail(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|log| {
            log.lines()
                .rev()
                .take(20)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_else(|_| "<no engine log>".to_owned())
}

/// The address a client should put in its TURN URI: a Tailscale interface when
/// present, then the default route's source address, then the first host
/// address. The operator never supplies a client-facing IP by hand.
fn discover_turn_host() -> Option<String> {
    if let Ok(output) = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "dev", "tailscale0"])
        .output()
        && output.status.success()
    {
        for token in String::from_utf8_lossy(&output.stdout).split_whitespace() {
            if let Some((address, _)) = token.split_once('/')
                && address.parse::<std::net::Ipv4Addr>().is_ok()
            {
                return Some(address.to_owned());
            }
        }
    }
    if let Ok(socket) = std::net::UdpSocket::bind(("0.0.0.0", 0))
        && socket.connect(("1.1.1.1", 80)).is_ok()
        && let Ok(address) = socket.local_addr()
        && !address.ip().is_loopback()
    {
        return Some(address.ip().to_string());
    }
    if let Ok(output) = Command::new("hostname").arg("-I").output()
        && output.status.success()
    {
        for token in String::from_utf8_lossy(&output.stdout).split_whitespace() {
            if token.parse::<std::net::Ipv4Addr>().is_ok() && token != "127.0.0.1" {
                return Some(token.to_owned());
            }
        }
    }
    None
}

fn free_udp_port() -> Option<u16> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.local_addr().ok().map(|address| address.port())
}

fn external_turn() -> Option<TurnConfig> {
    let host = env::var("RUMAHL_STREAM_TURN_HOST").ok()?;
    let port = env::var("RUMAHL_STREAM_TURN_PORT").ok()?.parse().ok()?;
    let username = env::var("RUMAHL_STREAM_TURN_USER").ok()?;
    let password = env::var("RUMAHL_STREAM_TURN_PASS").ok()?;
    if host.is_empty() || username.is_empty() || password.is_empty() {
        return None;
    }
    Some(TurnConfig {
        host,
        port,
        username,
        password,
    })
}

/// Start a local coTURN for this session, or hand over an operator-provided
/// endpoint. If neither is available the engine gets no TURN at all: the
/// public service the engine ships as a default is never used for a rumahl
/// desktop. WebSockets remain the fallback for a path without a relay.
fn start_session_turn(runtime: &Path) -> SessionTurn {
    match env::var("RUMAHL_STREAM_TURN").as_deref() {
        Ok("off") | Ok("none") | Ok("adapter") => return SessionTurn::none(),
        _ => {}
    }
    if let Some(config) = external_turn() {
        return SessionTurn {
            config: Some(config),
            child: None,
        };
    }
    let Some(host) = discover_turn_host() else {
        eprintln!("rumahl stream turn: no host address found; WebRTC uses host candidates only");
        return SessionTurn::none();
    };
    let Some(port) = free_udp_port() else {
        eprintln!("rumahl stream turn: no free UDP port; WebRTC uses host candidates only");
        return SessionTurn::none();
    };
    let username = "rumahl".to_owned();
    let password = random_token();
    let binary = env::var("RUMAHL_STREAM_TURN_SERVER").unwrap_or_else(|_| "turnserver".to_owned());
    // `selkies session` empties its runtime directory on startup, so the relay
    // keeps its log and user database beside that directory, not inside it.
    let log_path = runtime.with_extension("turn.log");
    let db_path = runtime.with_extension("turn.db");
    let Ok(log) = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
    else {
        return SessionTurn::none();
    };
    let Ok(log_error) = log.try_clone() else {
        return SessionTurn::none();
    };
    let range =
        env::var("RUMAHL_STREAM_TURN_RELAY_RANGE").unwrap_or_else(|_| "49152-65535".to_owned());
    let (min_port, max_port) = range
        .split_once('-')
        .and_then(|(min, max)| Some((min.parse::<u16>().ok()?, max.parse::<u16>().ok()?)))
        .unwrap_or((49152, 65535));
    let mut command = Command::new(binary);
    command
        .arg("--lt-cred-mech")
        .arg("--user")
        .arg(format!("{username}:{password}"))
        .arg("--realm")
        .arg("rumahl")
        .arg("--listening-ip=0.0.0.0")
        .arg("--listening-port")
        .arg(port.to_string())
        .arg("--external-ip")
        .arg(&host)
        .arg("--min-port")
        .arg(min_port.to_string())
        .arg("--max-port")
        .arg(max_port.to_string())
        .arg("--no-cli")
        .arg("--userdb")
        .arg(db_path)
        .arg("--log-file=stdout")
        .arg("--allow-loopback-peers")
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_error));
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            eprintln!("rumahl stream turn: cannot start coTURN: {error}");
            return SessionTurn::none();
        }
    };
    std::thread::sleep(Duration::from_millis(250));
    let mut child = child;
    match child.try_wait() {
        Ok(None) => SessionTurn {
            config: Some(TurnConfig {
                host,
                port,
                username,
                password,
            }),
            child: Some(child),
        },
        _ => {
            eprintln!("rumahl stream turn: coTURN exited during startup");
            SessionTurn::none()
        }
    }
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn kill(child: &mut Child) {
    let pid = child.id() as i32;
    if pid > 1 {
        // The engine was started in its own process group, so this also stops
        // the compositor and every helper it spawned.
        // SAFETY: a negative PID addresses the child's process group.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        // Give the adapter time to stop the container gracefully; the engine
        // and the app inside it persist their session on SIGTERM.
        for _ in 0..80 {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // SAFETY: see above; the group is ours because process_group(0) ran.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    } else {
        let _ = child.kill();
    }
    let _ = child.wait();
}

/// Reads the private guest bridge. It starts before the guest agent and retries
/// until the adapter has published the socket; a session without an agent is
/// simply a session without intents and window events.
/// Accepts guest bridge connections. Each connection authenticates with the
/// session token in its `hello`; the compositor keeps one open for window
/// events, while launchers may open short connections for one intent each.
fn spawn_bridge_listener(
    listener: UnixListener,
    token: String,
    id: String,
    provider: Arc<RegisteredStreamProvider>,
    shutdown: Arc<AtomicBool>,
    close: Arc<AtomicU8>,
    background: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        while !shutdown.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let token = token.clone();
                    let id = id.clone();
                    let provider = provider.clone();
                    let close = close.clone();
                    let background = background.clone();
                    std::thread::spawn(move || {
                        handle_bridge_connection(stream, token, id, provider, close, background)
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(_) => return,
            }
        }
    });
}

/// How long a snapshot with no app toplevel must persist before the session is
/// treated as gone. A resize or DPI change closes the old surface and maps the
/// new one a moment later, so a momentarily empty list proves nothing. Closing
/// and reopening a streamed app within this window reuses the live container.
const CLOSE_GRACE: Duration = Duration::from_secs(30);

/// Cancels a pending close and invalidates the grace timer watching it.
fn cancel_pending_close(pending: &mut Option<(u64, Instant)>, epoch: &AtomicU64) {
    if pending.take().is_some() {
        epoch.fetch_add(1, Ordering::Relaxed);
    }
}

/// A snapshot that shows an app window cancels a pending close; one that stays
/// windowless past the grace period means the app really left. Dialog-only
/// lists count as windowless: an app that only ever shows a dialog ends through
/// the guest's `session_closed` signal.
fn windowless_past_grace(
    pending: &mut Option<(u64, Instant)>,
    epoch: &AtomicU64,
    windows: &[StreamWindowInfo],
    now: Instant,
) -> bool {
    let Some((_, since)) = *pending else {
        return false;
    };
    if windows.iter().any(|window| !window.dialog) {
        cancel_pending_close(pending, epoch);
        return false;
    }
    now.saturating_duration_since(since) >= CLOSE_GRACE
}

fn handle_bridge_connection(
    stream: UnixStream,
    token: String,
    id: String,
    provider: Arc<RegisteredStreamProvider>,
    close: Arc<AtomicU8>,
    background: Arc<AtomicBool>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let mut writer = stream.try_clone().ok();
    let mut reader = BufReader::new(stream);
    let mut authenticated = false;
    let mut topbar = false;
    // The first mapped toplevel is the app's main window; later toplevels are
    // dialogs or helper windows and must not close the OS window.
    let mut primary: Option<String> = None;
    // Closing one window of a multi-window app is not the app leaving. Defer
    // the decision to the window snapshot the guest sends right afterwards,
    // and only then after a grace period: a resize or a DPI change closes the
    // old toplevel and maps the new one a moment later.
    let mut pending_close: Option<(u64, Instant)> = None;
    let close_epoch = Arc::new(AtomicU64::new(0));
    loop {
        let mut line = String::new();
        match std::io::Read::take(&mut reader, 64 * 1024 + 1).read_line(&mut line) {
            Ok(0) => return,
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return,
        }
        if line.len() > 64 * 1024 {
            return;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if !authenticated {
            let hello = value.get("type").and_then(|value| value.as_str()) == Some("hello");
            let token_ok =
                value.get("token").and_then(|value| value.as_str()) == Some(token.as_str());
            if !hello || !token_ok {
                return;
            }
            if value.get("client").and_then(|value| value.as_str()) == Some("files") {
                if let Some(mut writer) = writer.take() {
                    let _ = reader
                        .get_ref()
                        .set_read_timeout(Some(Duration::from_secs(30)));
                    let _ = writer.set_write_timeout(Some(Duration::from_secs(30)));
                    let mut request = String::new();
                    let mut limited = BufReader::new(std::io::Read::take(
                        reader,
                        rumahl_platform_web::BRIDGE_FILE_MESSAGE_LIMIT + 1,
                    ));
                    if limited.read_line(&mut request).is_ok()
                        && request.ends_with('\n')
                        && request.len() as u64 <= rumahl_platform_web::BRIDGE_FILE_MESSAGE_LIMIT
                        && let Ok(payload) = serde_json::from_str(&request)
                    {
                        let reply = match provider.guest_file_request(&id, payload) {
                            Ok(value) => value,
                            Err(error) => {
                                serde_json::json!({"error": rumahl_platform_web::file_error_code(error)})
                            }
                        };
                        let _ = serde_json::to_writer(&mut writer, &reply);
                        let _ = writer.write_all(b"\n");
                    }
                }
                return;
            }
            topbar = value.get("client").and_then(|value| value.as_str()) == Some("topbar");
            authenticated = true;
            if value.get("client").is_none()
                && let Some(writer) = writer.take()
            {
                // Host actions (focus/close a guest toplevel) need a writable
                // half while the same connection keeps reporting events.
                let _ = writer.set_write_timeout(Some(Duration::from_secs(2)));
                let (sender, receiver) = std::sync::mpsc::channel::<String>();
                let window_state = value
                    .get("capabilities")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|capabilities| {
                        capabilities
                            .iter()
                            .any(|entry| entry.as_str() == Some("window-state"))
                    });
                provider.register_host_actions(&id, sender, window_state);
                std::thread::spawn(move || {
                    let mut writer = writer;
                    while let Ok(line) = receiver.recv() {
                        if writer.write_all(line.as_bytes()).is_err()
                            || writer.write_all(b"\n").is_err()
                        {
                            break;
                        }
                    }
                });
            }
            continue;
        }
        let Some(kind) = value.get("type").and_then(|value| value.as_str()) else {
            continue;
        };
        if kind == "session_closed" {
            // The app command ended. Forward the close right away instead of
            // waiting for the monitor tick so the Shell never keeps a dead
            // stream window (including after a dialog-only crash).
            let window = provider
                .primary_window(&id)
                .unwrap_or_else(|| "w0".to_owned());
            provider.push_window_event(
                &id,
                StreamWindowEvent {
                    kind: "window_closed".into(),
                    id: window,
                    axis: None,
                    edges: None,
                    value: None,
                    x: None,
                    y: None,
                    display: Some(0),
                },
            );
            close.fetch_max(
                if value.get("failed").and_then(|failed| failed.as_bool()) == Some(true) {
                    2
                } else {
                    3
                },
                Ordering::Relaxed,
            );
            continue;
        }
        if kind == "windows" {
            let windows = value
                .get("windows")
                .and_then(|value| value.as_array())
                .map(|windows| {
                    windows
                        .iter()
                        .filter_map(|window| {
                            Some(StreamWindowInfo {
                                id: window.get("id")?.as_str()?.to_owned(),
                                title: window
                                    .get("title")
                                    .and_then(|value| value.as_str())
                                    .unwrap_or_default()
                                    .to_owned(),
                                app_id: window
                                    .get("appId")
                                    .and_then(|value| value.as_str())
                                    .unwrap_or_default()
                                    .to_owned(),
                                app_instance: window
                                    .get("appInstance")
                                    .and_then(|value| value.as_str())
                                    .unwrap_or_default()
                                    .to_owned(),
                                csd: window
                                    .get("csd")
                                    .and_then(|value| value.as_bool())
                                    .unwrap_or(false),
                                x: window
                                    .get("x")
                                    .and_then(|value| value.as_i64())
                                    .and_then(|value| i32::try_from(value).ok())
                                    .unwrap_or(0),
                                y: window
                                    .get("y")
                                    .and_then(|value| value.as_i64())
                                    .and_then(|value| i32::try_from(value).ok())
                                    .unwrap_or(0),
                                width: window
                                    .get("width")
                                    .and_then(|value| value.as_u64())
                                    .and_then(|value| u32::try_from(value).ok())
                                    .unwrap_or(0),
                                height: window
                                    .get("height")
                                    .and_then(|value| value.as_u64())
                                    .and_then(|value| u32::try_from(value).ok())
                                    .unwrap_or(0),
                                floating: window
                                    .get("floating")
                                    .and_then(|value| value.as_bool())
                                    .unwrap_or(false),
                                dialog: window
                                    .get("dialog")
                                    .and_then(|value| value.as_bool())
                                    .unwrap_or(false),
                                display: window
                                    .get("display")
                                    .and_then(|value| value.as_u64())
                                    .and_then(|value| u32::try_from(value).ok())
                                    .unwrap_or(0),
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if background.load(Ordering::Relaxed) {
                cancel_pending_close(&mut pending_close, &close_epoch);
            } else if windowless_past_grace(
                &mut pending_close,
                &close_epoch,
                &windows,
                Instant::now(),
            ) {
                close.fetch_max(1, Ordering::Relaxed);
            }
            // The main toplevel is the first non-dialog window; the guest
            // floats every toplevel, so floating itself cannot identify a
            // dialog. Closing a dialog (Chrome's first-boot terms, metrics or
            // default-browser prompt) must not end the app, and an app that
            // only ever shows a dialog is closed through the guest's
            // session_closed signal instead.
            let still_open = primary
                .as_ref()
                .is_some_and(|id| windows.iter().any(|window| &window.id == id));
            if !still_open {
                primary = windows
                    .iter()
                    .find(|window| !window.dialog)
                    .map(|window| window.id.clone());
            }
            provider.set_windows(&id, windows);
            continue;
        }
        if kind == "drag_state" || kind == "drag_result" {
            provider.guest_drag_event(&id, &value);
            continue;
        }
        if kind == "intent" {
            let Some(app) = value.get("app").and_then(|value| value.as_str()) else {
                continue;
            };
            let mut intent = StreamIntent::new(app);
            intent.path = value
                .get("path")
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            intent.route = value
                .get("route")
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            intent.page = value
                .get("page")
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            provider.push_intent(&id, intent);
            continue;
        }
        if matches!(
            kind,
            "move_started"
                | "move_delta"
                | "move_ended"
                | "resize_started"
                | "resize_ended"
                | "window_closed"
                | "focus_changed"
                | "window_menu"
                | "toggle_maximize"
                | "minimize"
                | "maximize"
                | "fullscreen"
        ) {
            let Some(window) = value.get("id").and_then(|value| value.as_str()) else {
                continue;
            };
            // The host topbar is a separate bridge client. Resolve its app id
            // to the session's main window from the compositor inventory; a
            // stale "w1" must never hit another window.
            let window = if topbar {
                provider
                    .primary_window(&id)
                    .unwrap_or_else(|| window.to_owned())
            } else {
                window.to_owned()
            };
            // A dialog shares its parent's output. Other normal toplevels
            // have their own OS windows and can report state independently.
            if matches!(
                kind,
                "minimize" | "maximize" | "fullscreen" | "window_menu" | "toggle_maximize"
            ) && provider.guest_window_is_dialog(&id, &window)
            {
                continue;
            }
            if kind == "window_closed" {
                // A guest dialog closing is not the app leaving. Only the main
                // toplevel (or the host topbar, which has no primary list) may
                // end the app. Other windows of a multi-window app keep the
                // session alive; the following window snapshot decides.
                if !topbar && primary.as_deref() != Some(window.as_str()) {
                    continue;
                }
                primary = None;
                if background.load(Ordering::Relaxed) {
                    // The window disappears while the engine, app process and
                    // background sync keep running without the display stream.
                    provider.push_window_event(
                        &id,
                        StreamWindowEvent {
                            kind: "window_closed".into(),
                            id: window,
                            axis: None,
                            edges: None,
                            value: None,
                            x: None,
                            y: None,
                            display: Some(0),
                        },
                    );
                    continue;
                }
                // A snapshot with no app window only ends the session once it
                // outlives the grace period; a remapped toplevel cancels it.
                let ticket = close_epoch.fetch_add(1, Ordering::Relaxed) + 1;
                pending_close = Some((ticket, Instant::now()));
                eprintln!(
                    "rumahl stream {id}: main toplevel closed, waiting {CLOSE_GRACE:?} for a remap"
                );
                let close = close.clone();
                let close_epoch = close_epoch.clone();
                let background = background.clone();
                let id = id.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(CLOSE_GRACE);
                    if close_epoch.load(Ordering::Relaxed) == ticket
                        && !background.load(Ordering::Relaxed)
                    {
                        eprintln!("rumahl stream {id}: no toplevel after the grace period, ending");
                        close.fetch_max(1, Ordering::Relaxed);
                    }
                });
                continue;
            }
            provider.push_window_event(
                &id,
                StreamWindowEvent {
                    kind: kind.to_owned(),
                    id: window,
                    axis: value
                        .get("axis")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned),
                    edges: value
                        .get("edges")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned),
                    value: value.get("value").and_then(|value| value.as_bool()),
                    x: value.get("x").and_then(|value| value.as_f64()),
                    y: value.get("y").and_then(|value| value.as_f64()),
                    display: Some(
                        value
                            .get("display")
                            .and_then(|value| value.as_u64())
                            .and_then(|value| u32::try_from(value).ok())
                            .unwrap_or(0),
                    ),
                },
            );
        }
    }
}

fn provision_token(
    socket: &Path,
    master_token: &str,
    id: &str,
    token: &str,
) -> Result<(), StreamSupervisorError> {
    let body = serde_json::json!({ (token): {"role": "controller", "slot": 1} }).to_string();
    let path = format!("/api/v1/shell/streams/{id}/api/tokens");
    let mut stream = UnixStream::connect(socket).map_err(StreamSupervisorError::Io)?;
    stream
        .set_read_timeout(Some(TOKEN_TIMEOUT))
        .map_err(StreamSupervisorError::Io)?;
    stream
        .set_write_timeout(Some(TOKEN_TIMEOUT))
        .map_err(StreamSupervisorError::Io)?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAuthorization: Bearer {master_token}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(StreamSupervisorError::Io)?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(StreamSupervisorError::Io)?;
    let status = response.lines().next().unwrap_or("").to_owned();
    if status.split_whitespace().nth(1) != Some("200") {
        return Err(StreamSupervisorError::TokenRejected(status));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumahl_core::{SessionId, UserId};
    use rumahl_platform_web::StreamProvider;
    use std::os::unix::fs::PermissionsExt;

    fn fake_engine(directory: &Path) -> PathBuf {
        let path = directory.join("fake-engine.py");
        fs::write(
            &path,
            r#"#!/usr/bin/env python3
import os, socket, sys, threading, time
args = sys.argv
with open(os.path.join(os.path.dirname(__file__), "engine-args.txt"), "a") as log:
    log.write("\n".join(args) + "\n---\n")
def value(name):
    return args[args.index(name) + 1] if name in args else None
path = value("--unix-socket")
runtime = value("--runtime-dir")
bridge = os.environ.get("RUMAHL_STREAM_BRIDGE_SOCKET")
token = os.environ.get("RUMAHL_BRIDGE_TOKEN", "")
os.makedirs(runtime, exist_ok=True)
if bridge:
    def bridge_client():
        deadline = time.time() + 10
        while True:
            try:
                connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                connection.connect(bridge)
                break
            except OSError:
                if time.time() > deadline:
                    return
                time.sleep(0.05)
        connection.sendall(('{"type":"hello","token":"%s"}\n' % token).encode())
        connection.sendall(b'{"type":"intent","app":"files"}\n')
        time.sleep(1)
    threading.Thread(target=bridge_client, daemon=True).start()
try:
    os.unlink(path)
except FileNotFoundError:
    pass
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(path)
server.listen(4)
while True:
    connection, _ = server.accept()
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = connection.recv(4096)
        if not chunk:
            break
        data += chunk
    connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
    connection.close()
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    fn window(id: &str, dialog: bool) -> StreamWindowInfo {
        StreamWindowInfo {
            id: id.into(),
            title: String::new(),
            app_id: String::new(),
            app_instance: String::new(),
            csd: false,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            floating: false,
            dialog,
            display: 0,
        }
    }

    #[test]
    fn a_remapped_toplevel_cancels_the_pending_close() {
        let epoch = AtomicU64::new(7);
        let mut pending = Some((8, Instant::now()));
        assert!(!windowless_past_grace(
            &mut pending,
            &epoch,
            &[window("w2", false)],
            Instant::now() + CLOSE_GRACE * 2
        ));
        assert!(pending.is_none());
        assert_eq!(epoch.load(Ordering::Relaxed), 8);
    }

    #[test]
    fn only_a_windowless_snapshot_past_the_grace_ends_the_session() {
        let epoch = AtomicU64::new(0);
        let since = Instant::now();
        let mut pending = Some((1, since));
        assert!(!windowless_past_grace(&mut pending, &epoch, &[], since));
        assert!(!windowless_past_grace(
            &mut pending,
            &epoch,
            &[window("dialog", true)],
            since
        ));
        assert!(windowless_past_grace(
            &mut pending,
            &epoch,
            &[],
            since + CLOSE_GRACE
        ));
    }

    #[test]
    fn a_second_browser_session_shares_the_running_installation() {
        let directory = tempfile::tempdir().unwrap();
        let provider = Arc::new(RegisteredStreamProvider::new());
        let supervisor = LocalStreamSupervisor {
            config: LocalStreamSupervisorConfig {
                engine: fake_engine(directory.path()),
                session_command: "true".into(),
                runtime_root: directory.path().join("streaming"),
                state_root: directory.path().join("streaming-state"),
                host_display: None,
                wayland: false,
                max_frame_rate: 60,
                max_sessions_per_user: 2,
            },
            provider: provider.clone(),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            lifecycle: Mutex::new(()),
        };
        let user = UserId::new();
        let first_identity = ShellIdentity {
            user_id: user,
            session_id: SessionId::new(),
        };
        let second_identity = ShellIdentity {
            user_id: user,
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let profile = StreamProfile {
            app_entrypoint: "demo".into(),
            app_id: Some("com.example.demo".into()),
            guest_chrome: false,
            downloads_dir: None,
            startup_subapp: Some("0123456789abcdef0123456789abcdef".into()),
            width: None,
            height: None,
            frame_rate: Some(30),
            background: false,
        };
        let first = supervisor
            .start(first_identity, installation, "Stream Demo", &profile, None)
            .unwrap();
        let second = supervisor
            .start(second_identity, installation, "Stream Demo", &profile, None)
            .unwrap();
        assert_eq!(first.id, second.id);
        assert!(first.subapp_started && second.subapp_started);
        assert!(
            provider
                .resolve(first_identity, &first.id)
                .unwrap()
                .is_some(),
            "the first device keeps its running installation"
        );
        assert!(
            provider
                .resolve(second_identity, &second.id)
                .unwrap()
                .is_some(),
            "the second device joins the same installation"
        );
        assert!(supervisor.stop(&second.id));
    }

    #[test]
    fn starts_registers_reuses_and_stops_one_isolated_session() {
        use rumahl_core::AuditLog;

        let directory = tempfile::tempdir().unwrap();
        let provider = Arc::new(RegisteredStreamProvider::new());
        let audit = Arc::new(
            rumahl_persistence_sqlite::SqliteAuditLog::open(directory.path().join("audit.sqlite"))
                .unwrap(),
        );
        provider.set_audit(audit.clone());
        let supervisor = LocalStreamSupervisor {
            config: LocalStreamSupervisorConfig {
                engine: fake_engine(directory.path()),
                session_command: "true".into(),
                runtime_root: directory.path().join("streaming"),
                state_root: directory.path().join("streaming-state"),
                host_display: None,
                wayland: false,
                max_frame_rate: 60,
                max_sessions_per_user: 2,
            },
            provider: provider.clone(),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            lifecycle: Mutex::new(()),
        };
        let identity = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let profile = StreamProfile {
            app_entrypoint: "demo".into(),
            app_id: Some("com.example.demo".into()),
            guest_chrome: false,
            downloads_dir: None,
            startup_subapp: None,
            width: None,
            height: None,
            frame_rate: Some(30),
            background: false,
        };

        let session = supervisor
            .start(identity, installation, "Stream Demo", &profile, None)
            .unwrap();
        assert!(provider.resolve(identity, &session.id).unwrap().is_some());
        assert!(
            directory
                .path()
                .join("streaming-state")
                .join(installation.to_string())
                .is_dir()
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let intents = loop {
            let intents = provider.take_intents(identity, &session.id).unwrap();
            if !intents.is_empty() {
                break intents;
            }
            assert!(Instant::now() < deadline, "bridge intent did not arrive");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(intents, vec![StreamIntent::new("files")]);
        let args = fs::read_to_string(directory.path().join("engine-args.txt")).unwrap();
        assert!(args.lines().any(|arg| arg == "--wm"));
        assert!(args.lines().any(|arg| arg == "--desktop=false|locked"));
        assert!(!args.lines().any(|arg| arg == "--desktop=false"));
        let reused = supervisor
            .start(
                identity,
                installation,
                "Stream Demo",
                &profile,
                Some(&session.id),
            )
            .unwrap();
        assert_eq!(reused.id, session.id);
        assert!(supervisor.stop(&session.id));
        assert!(provider.resolve(identity, &session.id).unwrap().is_none());
        let events = audit.recent_system(4).unwrap();
        assert_eq!(events[0].action, AuditAction::AppRuntimeStopped);
        assert_eq!(events[1].action, AuditAction::AppRuntimeStarted);
    }

    #[test]
    fn a_host_display_session_also_locks_the_application_alone() {
        let directory = tempfile::tempdir().unwrap();
        let provider = Arc::new(RegisteredStreamProvider::new());
        let supervisor = LocalStreamSupervisor {
            config: LocalStreamSupervisorConfig {
                engine: fake_engine(directory.path()),
                session_command: "true".into(),
                runtime_root: directory.path().join("streaming"),
                state_root: directory.path().join("streaming-state"),
                host_display: Some("wayland-2".into()),
                wayland: true,
                max_frame_rate: 60,
                max_sessions_per_user: 2,
            },
            provider: provider.clone(),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            lifecycle: Mutex::new(()),
        };
        let identity = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let profile = StreamProfile {
            app_entrypoint: "main".into(),
            app_id: Some("com.google.chrome".into()),
            guest_chrome: true,
            downloads_dir: None,
            startup_subapp: None,
            width: None,
            height: None,
            frame_rate: Some(30),
            background: false,
        };

        let session = supervisor
            .start(identity, installation, "Google Chrome", &profile, None)
            .unwrap();
        let args = fs::read_to_string(directory.path().join("engine-args.txt")).unwrap();
        assert!(args.lines().any(|arg| arg == "--wayland-host-display"));
        assert!(args.lines().any(|arg| arg == "wayland-2"));
        assert!(args.lines().any(|arg| arg == "--desktop=false|locked"));
        assert!(!args.lines().any(|arg| arg == "--desktop=false"));
        assert!(supervisor.stop(&session.id));
    }
}
