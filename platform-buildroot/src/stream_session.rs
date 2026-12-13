//! The OS-owned session document for the native Streaming Engine.
//!
//! This is the Rust side of the `rumahl-streaming-session` contract in
//! streaming-engine PR #1. Apps never build this document: the supervisor
//! validates app preferences, resolves device policy, and writes one spec to
//! the worker's private standard input. Unknown fields, transport overrides,
//! credentials and permission decisions are therefore not representable here.

use std::path::{Component, Path, PathBuf};

use rumahl_core::STREAMING_ENGINE_CAPABILITY;

/// The two versioned transports the engine adapter accepts. WebRTC signalling
/// and ICE policy remain a separate project; the supervisor chooses the mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamTransport {
    WebSockets,
    WebRtc,
}

impl StreamTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WebSockets => "websockets",
            Self::WebRtc => "webrtc",
        }
    }
}

/// Every permission decision is explicit and defaults to denied. Audio enables
/// capture but not a microphone; microphone requires audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StreamPolicy {
    pub audio: bool,
    pub microphone: bool,
    pub camera: bool,
    pub clipboard_to_app: bool,
    pub clipboard_from_app: bool,
    pub file_upload: bool,
    pub file_download: bool,
    pub printing: bool,
}

impl StreamPolicy {
    /// A stream starts without clipboard, transfers, microphone, camera or
    /// printing. Callers opt in one decision at a time.
    pub fn locked_down() -> Self {
        Self::default()
    }

    fn validate(self) -> Result<(), StreamSessionSpecError> {
        if self.microphone && !self.audio {
            return Err(StreamSessionSpecError::MicrophoneRequiresAudio);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSessionSpec {
    session_id: String,
    unix_socket: PathBuf,
    master_token_file: PathBuf,
    transport: StreamTransport,
    max_frame_rate: u8,
    initial_frame_rate: u8,
    policy: StreamPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamSessionSpecError {
    InvalidSessionId,
    SocketMustBeAbsolute,
    SocketMustBeClean,
    TokenFileMustBeAbsolute,
    TokenFileMustBeClean,
    InvalidFrameRate,
    InitialFrameRateExceedsMaximum,
    MicrophoneRequiresAudio,
}

impl StreamSessionSpec {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: impl Into<String>,
        unix_socket: impl Into<PathBuf>,
        master_token_file: impl Into<PathBuf>,
        transport: StreamTransport,
        max_frame_rate: u8,
        initial_frame_rate: u8,
        policy: StreamPolicy,
    ) -> Result<Self, StreamSessionSpecError> {
        let session_id = session_id.into();
        if uuid::Uuid::try_parse(&session_id)
            .ok()
            .is_none_or(|parsed| parsed.to_string() != session_id)
        {
            return Err(StreamSessionSpecError::InvalidSessionId);
        }
        let unix_socket = unix_socket.into();
        clean_absolute(&unix_socket, true)?;
        let master_token_file = master_token_file.into();
        clean_absolute(&master_token_file, false)?;
        if !(1..=120).contains(&max_frame_rate) || !(1..=120).contains(&initial_frame_rate) {
            return Err(StreamSessionSpecError::InvalidFrameRate);
        }
        if initial_frame_rate > max_frame_rate {
            return Err(StreamSessionSpecError::InitialFrameRateExceedsMaximum);
        }
        policy.validate()?;
        Ok(Self {
            session_id,
            unix_socket,
            master_token_file,
            transport,
            max_frame_rate,
            initial_frame_rate,
            policy,
        })
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn unix_socket(&self) -> &Path {
        &self.unix_socket
    }

    pub fn master_token_file(&self) -> &Path {
        &self.master_token_file
    }

    pub fn transport(&self) -> StreamTransport {
        self.transport
    }

    pub fn max_frame_rate(&self) -> u8 {
        self.max_frame_rate
    }

    pub fn initial_frame_rate(&self) -> u8 {
        self.initial_frame_rate
    }

    pub fn policy(&self) -> StreamPolicy {
        self.policy
    }

    /// Serializes exactly the versioned adapter document. It intentionally has
    /// no knobs for codec, listener, executable, environment or credentials.
    pub fn to_json(&self) -> serde_json::Value {
        let socket = self
            .unix_socket
            .to_str()
            .expect("validated session paths are UTF-8");
        let token = self
            .master_token_file
            .to_str()
            .expect("validated session paths are UTF-8");
        let policy = self.policy;
        serde_json::json!({
            "capability": STREAMING_ENGINE_CAPABILITY,
            "session_id": self.session_id,
            "unix_socket": socket,
            "master_token_file": token,
            "transport": self.transport.as_str(),
            "max_frame_rate": self.max_frame_rate,
            "initial_frame_rate": self.initial_frame_rate,
            "policy": {
                "audio": policy.audio,
                "microphone": policy.microphone,
                "camera": policy.camera,
                "clipboard_to_app": policy.clipboard_to_app,
                "clipboard_from_app": policy.clipboard_from_app,
                "file_upload": policy.file_upload,
                "file_download": policy.file_download,
                "printing": policy.printing,
            },
        })
    }
}

fn clean_absolute(path: &Path, socket: bool) -> Result<(), StreamSessionSpecError> {
    let error = if socket {
        StreamSessionSpecError::SocketMustBeAbsolute
    } else {
        StreamSessionSpecError::TokenFileMustBeAbsolute
    };
    if !path.is_absolute() {
        return Err(error);
    }
    let clean = path
        .components()
        .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
    if !clean || path.to_str().is_none() {
        return Err(if socket {
            StreamSessionSpecError::SocketMustBeClean
        } else {
            StreamSessionSpecError::TokenFileMustBeClean
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";

    fn spec() -> StreamSessionSpec {
        StreamSessionSpec::new(
            SESSION,
            "/run/rumahl/streaming/session.sock",
            "/run/rumahl/secrets/session.token",
            StreamTransport::WebSockets,
            60,
            30,
            StreamPolicy::locked_down(),
        )
        .unwrap()
    }

    #[test]
    fn serializes_the_exact_versioned_adapter_document() {
        let value = spec().to_json();
        assert_eq!(
            value,
            serde_json::json!({
                "capability": "com.rumahl.streaming.v1",
                "session_id": SESSION,
                "unix_socket": "/run/rumahl/streaming/session.sock",
                "master_token_file": "/run/rumahl/secrets/session.token",
                "transport": "websockets",
                "max_frame_rate": 60,
                "initial_frame_rate": 30,
                "policy": {
                    "audio": false,
                    "microphone": false,
                    "camera": false,
                    "clipboard_to_app": false,
                    "clipboard_from_app": false,
                    "file_upload": false,
                    "file_download": false,
                    "printing": false,
                },
            })
        );
        let serialized = serde_json::to_string(&value).unwrap();
        assert!(!serialized.contains("codec"));
        assert!(!serialized.contains("master_token\""));
    }

    #[test]
    fn defaults_to_no_input_or_peripheral_permission() {
        let policy = StreamPolicy::locked_down();
        assert!(!policy.audio);
        assert!(!policy.microphone);
        assert!(!policy.camera);
        assert!(!policy.clipboard_to_app);
        assert!(!policy.clipboard_from_app);
        assert!(!policy.file_upload);
        assert!(!policy.file_download);
        assert!(!policy.printing);
    }

    #[test]
    fn rejects_unsafe_paths_and_noncanonical_ids() {
        for (socket, token) in [
            ("relative.sock", "/run/rumahl/secrets/session.token"),
            ("/run/../session.sock", "/run/rumahl/secrets/session.token"),
            ("/run/rumahl/streaming/session.sock", "relative.token"),
            (
                "/run/rumahl/streaming/session.sock",
                "/run/../session.token",
            ),
        ] {
            assert!(
                StreamSessionSpec::new(
                    SESSION,
                    socket,
                    token,
                    StreamTransport::WebSockets,
                    60,
                    30,
                    StreamPolicy::locked_down(),
                )
                .is_err()
            );
        }
        for session in [
            "not-a-uuid",
            "4485F47E-A1CD-4B7B-A7C2-203086BE13F5",
            "{4485f47e-a1cd-4b7b-a7c2-203086be13f5}",
        ] {
            assert!(
                StreamSessionSpec::new(
                    session,
                    "/run/rumahl/streaming/session.sock",
                    "/run/rumahl/secrets/session.token",
                    StreamTransport::WebSockets,
                    60,
                    30,
                    StreamPolicy::locked_down(),
                )
                .is_err()
            );
        }
    }

    #[test]
    fn bounds_frame_rates_and_dependent_permissions() {
        let base = || {
            (
                "/run/rumahl/streaming/session.sock",
                "/run/rumahl/secrets/session.token",
            )
        };
        for (maximum, initial) in [(0, 0), (121, 30), (60, 0), (30, 60), (120, 121)] {
            let (socket, token) = base();
            assert_eq!(
                StreamSessionSpec::new(
                    SESSION,
                    socket,
                    token,
                    StreamTransport::WebSockets,
                    maximum,
                    initial,
                    StreamPolicy::locked_down(),
                ),
                Err(
                    if !(1..=120).contains(&maximum) || !(1..=120).contains(&initial) {
                        StreamSessionSpecError::InvalidFrameRate
                    } else {
                        StreamSessionSpecError::InitialFrameRateExceedsMaximum
                    }
                )
            );
        }
        let (socket, token) = base();
        let microphone_without_audio = StreamPolicy {
            microphone: true,
            ..StreamPolicy::locked_down()
        };
        assert_eq!(
            StreamSessionSpec::new(
                SESSION,
                socket,
                token,
                StreamTransport::WebSockets,
                60,
                30,
                microphone_without_audio,
            ),
            Err(StreamSessionSpecError::MicrophoneRequiresAudio)
        );
    }
}
