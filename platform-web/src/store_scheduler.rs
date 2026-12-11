//! OS-side update scheduler.
//!
//! The platform remembers the latest authenticated session per user, checks
//! the OS-owned store sources on a timer (and when sources or the update policy
//! change) and installs automatic updates through the same OS install jobs.
//! The shell only displays the cached result; it no longer triggers checks.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rumahl_core::BrowserProfileId;
use serde_json::{Value, json};

use crate::GatewayState;

const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const FIRST_DELAY: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_secs(30);

struct Watcher {
    user: rumahl_core::UserId,
    device: Option<String>,
    next: Instant,
}

struct CheckState {
    checked_at: u64,
    updates: Vec<Value>,
    failed: Vec<String>,
}

static WATCHERS: LazyLock<Mutex<HashMap<String, Watcher>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static STATES: LazyLock<Mutex<HashMap<String, CheckState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static STARTED: OnceLock<()> = OnceLock::new();

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn state_json(user_id: &str) -> Value {
    let state = STATES.lock().ok().and_then(|states| {
        states.get(user_id).map(|entry| {
            (
                entry.checked_at,
                entry.updates.clone(),
                entry.failed.clone(),
            )
        })
    });
    match state {
        Some((checked_at, updates, failed)) => json!({
            "checkVersion": 1,
            "checkedAt": checked_at,
            "checking": false,
            "updates": updates,
            "failed": failed,
        }),
        None => json!({
            "checkVersion": 1,
            "checkedAt": 0,
            "checking": false,
            "updates": [],
            "failed": [],
        }),
    }
}

pub(crate) fn state(user: rumahl_core::UserId) -> Value {
    state_json(&user.to_string())
}

fn record(user_id: &str, updates: &[Value], failed: &[String]) {
    if let Ok(mut states) = STATES.lock() {
        // Keep the state map bounded.
        if states.len() > 256 {
            states.clear();
        }
        states.insert(
            user_id.to_owned(),
            CheckState {
                checked_at: now_seconds(),
                updates: updates.to_vec(),
                failed: failed.to_vec(),
            },
        );
    }
}

/// Remembers a user (and their device) so the scheduler keeps checking without
/// any browser session open.
pub(crate) fn remember(user: rumahl_core::UserId, device: Option<&str>) {
    let Ok(mut watchers) = WATCHERS.lock() else {
        return;
    };
    let key = user.to_string();
    match watchers.get_mut(&key) {
        Some(watcher) => {
            if device.is_some() {
                watcher.device = device.map(str::to_owned);
            }
        }
        None => {
            watchers.insert(
                key,
                Watcher {
                    user,
                    device: device.map(str::to_owned),
                    next: Instant::now() + FIRST_DELAY,
                },
            );
        }
    }
}

/// Runs a check for this user soon (sources, policy or catalog changed).
pub(crate) fn trigger(user: rumahl_core::UserId) {
    if let Ok(mut watchers) = WATCHERS.lock()
        && let Some(watcher) = watchers.get_mut(&user.to_string())
    {
        watcher.next = Instant::now() + Duration::from_secs(1);
    }
}

/// A check now for one account; also applies automatic updates.
pub(crate) async fn run_now(
    state: &Arc<GatewayState>,
    user: rumahl_core::UserId,
    device: Option<&str>,
) -> Result<Value, ()> {
    remember(user, device);
    let (updates, failed) = crate::store_sources::compute_updates(state, user, device).await?;
    let key = user.to_string();
    record(&key, &updates, &failed);
    apply_automatic(state, user, device, &updates).await;
    Ok(state_json(&key))
}

async fn apply_automatic(
    state: &Arc<GatewayState>,
    user: rumahl_core::UserId,
    device: Option<&str>,
    updates: &[Value],
) {
    let Some(apps) = state.apps.clone() else {
        return;
    };
    let user_id = user.to_string();
    let Ok(policy) = crate::store_sources::policy_for(state.state_dir.as_deref(), &user_id) else {
        return;
    };
    let Some(device) = device.and_then(BrowserProfileId::parse) else {
        return;
    };
    for update in updates {
        // A major upgrade changes the maintenance line and needs an explicit
        // consent in the store. Automatic updates only follow the current line.
        if update.get("updateKind").and_then(Value::as_str) == Some("major") {
            continue;
        }
        // Web and container packages follow the per-account update policy.
        // Native packages still need an explicit install decision.
        let runtime = update.get("runtime").and_then(Value::as_str);
        if runtime != Some("web") && runtime != Some("container") {
            continue;
        }
        let Some(app_id) = update.get("appId").and_then(Value::as_str) else {
            continue;
        };
        if !policy.apps.get(app_id).copied().unwrap_or(policy.all) {
            continue;
        }
        if apps.install_jobs.active_for_app(user, app_id) {
            continue;
        }
        crate::server::start_scheduled_update(state, user, device, update).await;
    }
}

/// Starts the scheduler once per process.
pub(crate) fn start(state: Arc<GatewayState>) {
    if STARTED.get().is_some() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if STARTED.set(()).is_err() {
        return;
    }
    handle.spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            let due: Vec<(rumahl_core::UserId, Option<String>)> = {
                let Ok(mut watchers) = WATCHERS.lock() else {
                    continue;
                };
                let now = Instant::now();
                let mut due = Vec::new();
                for watcher in watchers.values_mut() {
                    if watcher.next > now {
                        continue;
                    }
                    watcher.next = now + CHECK_INTERVAL;
                    due.push((watcher.user, watcher.device.clone()));
                }
                due
            };
            for (user, device) in due {
                let _ = run_now(&state, user, device.as_deref()).await;
            }
        }
    });
}
