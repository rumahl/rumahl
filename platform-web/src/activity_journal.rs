//! Administrative view of the retained host journal. App-scoped logs use the
//! regular installation authorization in app_logs instead.
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, sync::Semaphore};

use crate::{
    GatewayState, ShellBackendError,
    server::{administrator, authenticate, credential, error, secure_headers},
};

const PAGE_SIZE: usize = 100;
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
static READERS: Semaphore = Semaphore::const_new(3);

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route("/api/v1/shell/activity/journal", get(journal))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JournalQuery {
    channel: String,
    level: Option<String>,
    cursor: Option<String>,
    around: Option<u64>,
}

fn valid_cursor(cursor: &str) -> bool {
    !cursor.is_empty()
        && cursor.len() <= 512
        && cursor
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b';' | b'=' | b'_' | b'-'))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

/// Removes terminal color/control sequences before journal lines reach the
/// activity viewer. The shell also parses framework prefixes into readable
/// level/context/message fields, but no raw escape bytes should cross the API.
fn clean_journal_message(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            match characters.peek().copied() {
                Some('[') => {
                    characters.next();
                    for next in characters.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    characters.next();
                    for next in characters.by_ref() {
                        if next == '\u{07}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            if characters.peek() == Some(&'\\') {
                                characters.next();
                            }
                            break;
                        }
                    }
                }
                Some(_) => {
                    characters.next();
                }
                None => {}
            }
            continue;
        }
        if character == '\r' || (character.is_control() && character != '\n' && character != '\t') {
            continue;
        }
        result.push(character);
    }
    result.chars().take(4000).collect()
}

fn entry(value: &Value) -> Option<Value> {
    let cursor = text(value, "__CURSOR").filter(|cursor| valid_cursor(cursor))?;
    let time = text(value, "__REALTIME_TIMESTAMP")?.parse::<u64>().ok()? / 1000;
    let priority = text(value, "PRIORITY")
        .and_then(|value| value.parse::<u8>().ok())
        .filter(|value| *value <= 7);
    let source = text(value, "CONTAINER_NAME")
        .or_else(|| text(value, "_SYSTEMD_UNIT"))
        .or_else(|| text(value, "SYSLOG_IDENTIFIER"))
        .unwrap_or("system");
    let diagnostics = [
        "_SYSTEMD_INVOCATION_ID",
        "_PID",
        "RESULT",
        "JOB_RESULT",
        "EXIT_CODE",
        "EXIT_STATUS",
        "ERRNO",
        "MESSAGE_ID",
        "UNIT",
        "JOB_TYPE",
        "TRIGGER_UNIT",
    ]
    .into_iter()
    .filter_map(|field| {
        text(value, field).map(|value| {
            (
                field.to_owned(),
                Value::String(value.chars().take(128).collect()),
            )
        })
    })
    .collect::<serde_json::Map<String, Value>>();
    let message = match value.get("MESSAGE")? {
        Value::String(message) => message.chars().take(4000).collect(),
        Value::Array(bytes) => {
            let bytes = bytes
                .iter()
                .take(4000)
                .map(|byte| u8::try_from(byte.as_u64()?).ok())
                .collect::<Option<Vec<_>>>()?;
            String::from_utf8_lossy(&bytes).into_owned()
        }
        // journald omits oversized field contents in JSON mode.
        Value::Null => {
            return Some(json!({
                "cursor": cursor, "at": time, "priority": priority,
                "source": source.chars().take(256).collect::<String>(), "message": null, "diagnostics": diagnostics,
            }));
        }
        _ => return None,
    };
    let message = clean_journal_message(&message);
    Some(json!({
        "cursor": cursor, "at": time, "priority": priority,
        "source": source.chars().take(256).collect::<String>(), "message": message, "diagnostics": diagnostics,
    }))
}

async fn journal(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<JournalQuery>,
    headers: HeaderMap,
) -> Response {
    let Ok(token) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &token).await {
        Ok(identity) => identity,
        Err(ShellBackendError::Unauthorized) => return error(StatusCode::UNAUTHORIZED),
        Err(ShellBackendError::Unavailable) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !administrator(&state, identity.user_id).await {
        return error(StatusCode::FORBIDDEN);
    }
    if !matches!(query.channel.as_str(), "system" | "containers")
        || query
            .cursor
            .as_deref()
            .is_some_and(|cursor| !valid_cursor(cursor))
    {
        return error(StatusCode::BAD_REQUEST);
    }
    if query
        .around
        .is_some_and(|at| at > 4_102_444_800_000 || query.cursor.is_some() || query.level.is_some())
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let priority = match query.level.as_deref() {
        None => None,
        Some("error") => Some("0..3"),
        Some("warning") => Some("4"),
        Some("information") => Some("5..7"),
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let Ok(_permit) = READERS.try_acquire() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let mut command = Command::new("journalctl");
    command
        .args([
            "--system",
            "--quiet",
            "--no-pager",
            "--reverse",
            "--output=json",
            "--output-fields=MESSAGE,PRIORITY,CONTAINER_NAME,_SYSTEMD_UNIT,SYSLOG_IDENTIFIER,_SYSTEMD_INVOCATION_ID,_PID,RESULT,JOB_RESULT,EXIT_CODE,EXIT_STATUS,ERRNO,MESSAGE_ID,UNIT,JOB_TYPE,TRIGGER_UNIT",
        ])
        .arg(format!("--lines={}", PAGE_SIZE + 2))
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(priority) = priority {
        command.arg(format!("--priority={priority}"));
    }
    if let Some(cursor) = &query.cursor {
        command.arg(format!("--cursor={cursor}"));
    }
    if let Some(at) = query.around {
        let seconds = at / 1000;
        command.args([
            format!("--since=@{}", seconds.saturating_sub(120)),
            format!("--until=@{}", seconds + 121),
        ]);
    }
    if query.channel == "containers" {
        command.args([
            "CONTAINER_TAG=rumahl-app",
            "+",
            "SYSLOG_IDENTIFIER=rumahl-app",
        ]);
    }

    let read = async {
        let mut child = command.spawn().ok()?;
        let mut output = Vec::new();
        child
            .stdout
            .take()?
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut output)
            .await
            .ok()?;
        if output.len() as u64 > MAX_OUTPUT || !child.wait().await.ok()?.success() {
            return None;
        }
        Some(output)
    };
    let Ok(Some(output)) = tokio::time::timeout(Duration::from_secs(5), read).await else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let mut entries: Vec<_> = output
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter_map(|value| entry(&value))
        .collect();
    if let Some(cursor) = query.cursor.as_deref() {
        let Some(position) = entries
            .iter()
            .position(|value| text(value, "cursor") == Some(cursor))
        else {
            // Rotation may have removed the entry while the viewer was paused.
            return error(StatusCode::CONFLICT);
        };
        entries.drain(..=position);
    }
    let has_more = entries.len() > PAGE_SIZE;
    entries.truncate(PAGE_SIZE);
    let next = has_more
        .then(|| entries.last().and_then(|value| text(value, "cursor")))
        .flatten();
    let mut response = Json(json!({ "journalVersion": 1, "entries": entries, "nextCursor": next }))
        .into_response();
    secure_headers(&mut response);
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projects_journal_fields_and_rejects_invalid_cursors() {
        let line = entry(&json!({
            "__CURSOR": "s=abc;i=3", "__REALTIME_TIMESTAMP": "1234000",
            "CONTAINER_NAME": "rumahl-app-test", "PRIORITY": "4", "EXIT_STATUS": "1", "MESSAGE": [226, 130, 172], "_ENV": "secret"
        })).unwrap();
        assert_eq!(line["at"], 1234);
        assert_eq!(line["source"], "rumahl-app-test");
        assert_eq!(line["message"], "€");
        let coloured = entry(&json!({
            "__CURSOR": "s=abc;i=4", "__REALTIME_TIMESTAMP": "1235000",
            "CONTAINER_NAME": "rumahl-app-test", "PRIORITY": "6",
            "MESSAGE": "\u{1b}[32m[Nest] 194 - LOG [Api] ready\u{1b}[39m\r"
        }))
        .unwrap();
        assert_eq!(coloured["message"], "[Nest] 194 - LOG [Api] ready");
        assert_eq!(line["priority"], 4);
        assert_eq!(line["diagnostics"]["EXIT_STATUS"], "1");
        assert!(line.get("_ENV").is_none());
        assert!(!valid_cursor("x\n--file=/tmp/demo"));
    }
}
