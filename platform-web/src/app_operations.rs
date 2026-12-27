//! Authoritative state for long-running app actions.
//!
//! The gateway records every install, update, uninstall and runtime action as
//! an operation, publishes stage changes on the shell event bus and keeps the
//! final result (or structured error) available to reconnecting clients. The
//! UI never infers completion from polling timers.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rumahl_core::UserId;
use rumahl_ui_contracts::ShellEvent;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::apps::{AppAccessError, AppOperationStage, AppProgressUpdate, ImportedApp};
use crate::events::ShellEventSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppOperationKind {
    Install,
    Update,
    Uninstall,
    Start,
    Stop,
}

impl AppOperationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Uninstall => "uninstall",
            Self::Start => "start",
            Self::Stop => "stop",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppOperationState {
    Running,
    Succeeded,
    Failed,
}

impl AppOperationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppOperationFailure {
    pub code: String,
    pub detail: Option<String>,
    pub retryable: bool,
}

impl AppOperationFailure {
    pub fn new(code: impl Into<String>, detail: Option<String>, retryable: bool) -> Self {
        Self {
            code: sanitize_code(&code.into()),
            detail: detail.as_deref().map(sanitize_detail),
            retryable,
        }
    }

    pub fn from_access_error(error: AppAccessError) -> Self {
        match error {
            AppAccessError::Denied => Self::new("permission-denied", None, false),
            AppAccessError::Unavailable => Self::new("app-service-unavailable", None, true),
            AppAccessError::SystemComponentRequired {
                capability,
                component,
                min_version,
            } => {
                let detail = match (component, min_version) {
                    (Some(component), Some(version)) => {
                        Some(format!("{capability}: {component} >= {version}"))
                    }
                    (Some(component), None) => Some(format!("{capability}: {component}")),
                    _ => Some(capability),
                };
                Self::new("system-component-required", detail, false)
            }
            AppAccessError::ConsentRequired => Self::new("consent-required", None, false),
            AppAccessError::Action {
                code,
                detail,
                retryable,
            } => Self::new(code, detail, retryable),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "detail": self.detail,
            "retryable": self.retryable,
        })
    }
}

fn sanitize_code(code: &str) -> String {
    let cleaned: String = code
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "operation-failed".to_owned()
    } else {
        cleaned
    }
}

fn log_detail(detail: Option<&str>) -> Option<String> {
    let detail: String = detail?.chars().take(200).collect();
    let detail = detail.trim();
    (!detail.is_empty()).then(|| detail.to_owned())
}

fn sanitize_detail(detail: &str) -> String {
    let mut cleaned = String::new();
    let mut last_space = false;
    for character in detail.chars() {
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
        if character.is_whitespace() {
            if !last_space {
                cleaned.push(' ');
            }
            last_space = true;
        } else {
            cleaned.push(character);
            last_space = false;
        }
        if cleaned.len() >= 280 {
            break;
        }
    }
    cleaned.trim().to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppOperationLogEntry {
    pub at: u64,
    pub stage: AppOperationStage,
    pub progress: u8,
    pub detail: Option<String>,
}

impl AppOperationLogEntry {
    fn to_json(&self) -> Value {
        json!({
            "at": self.at,
            "stage": self.stage.as_str(),
            "progress": self.progress,
            "detail": self.detail,
        })
    }
}

#[derive(Debug, Clone)]
pub struct AppOperationSnapshot {
    pub id: String,
    pub app_id: Option<String>,
    pub title: Option<String>,
    pub kind: AppOperationKind,
    pub state: AppOperationState,
    pub stage: AppOperationStage,
    pub progress: u8,
    pub detail: Option<String>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub result: Option<Value>,
    pub error: Option<AppOperationFailure>,
    pub log: Vec<AppOperationLogEntry>,
}

impl AppOperationSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "operationVersion": 1,
            "operationId": self.id,
            "appId": self.app_id,
            "title": self.title,
            "action": self.kind.as_str(),
            "state": self.state.as_str(),
            "stage": self.stage.as_str(),
            "progress": self.progress,
            "detail": self.detail,
            "startedAt": self.started_at,
            "finishedAt": self.finished_at,
            "result": self.result,
            "error": self.error.as_ref().map(AppOperationFailure::to_json),
            "log": self.log.iter().map(AppOperationLogEntry::to_json).collect::<Vec<_>>(),
        })
    }
}

#[derive(Clone)]
struct OperationRecord {
    owner: UserId,
    app_id: Option<String>,
    title: Option<String>,
    kind: AppOperationKind,
    state: AppOperationState,
    stage: AppOperationStage,
    progress: u8,
    detail: Option<String>,
    started_at: u64,
    finished_at: Option<u64>,
    result: Option<Value>,
    error: Option<AppOperationFailure>,
    log: Vec<AppOperationLogEntry>,
}

impl OperationRecord {
    fn snapshot(&self, id: &str) -> AppOperationSnapshot {
        AppOperationSnapshot {
            id: id.to_owned(),
            app_id: self.app_id.clone(),
            title: self.title.clone(),
            kind: self.kind,
            state: self.state,
            stage: self.stage,
            progress: self.progress,
            detail: self.detail.clone(),
            started_at: self.started_at,
            finished_at: self.finished_at,
            result: self.result.clone(),
            error: self.error.clone(),
            log: self.log.clone(),
        }
    }
}

struct Inner {
    records: HashMap<String, OperationRecord>,
    order: VecDeque<String>,
}

pub struct AppOperationManager {
    events: Arc<dyn ShellEventSource>,
    inner: Mutex<Inner>,
}

impl AppOperationManager {
    pub fn new(events: Arc<dyn ShellEventSource>) -> Self {
        Self {
            events,
            inner: Mutex::new(Inner {
                records: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }

    /// Starts one background action and returns its initial authoritative
    /// snapshot. A second action for the same app while one is still running
    /// is refused with `operation-in-progress` instead of racing it.
    pub fn start<F>(
        self: &Arc<Self>,
        owner: UserId,
        app_id: Option<String>,
        title: Option<String>,
        kind: AppOperationKind,
        task: F,
    ) -> Result<AppOperationSnapshot, AppAccessError>
    where
        F: FnOnce(AppOperationReporter) -> Result<Option<Value>, AppAccessError> + Send + 'static,
    {
        if app_id.is_none()
            && matches!(
                kind,
                AppOperationKind::Uninstall | AppOperationKind::Start | AppOperationKind::Stop
            )
        {
            return Err(AppAccessError::Action {
                code: "app-id-missing".to_owned(),
                detail: None,
                retryable: false,
            });
        }
        let id = Uuid::now_v7().to_string();
        let started_at = now_seconds();
        let snapshot = {
            let mut inner = self.inner.lock().map_err(|_| AppAccessError::Action {
                code: "operations-unavailable".to_owned(),
                detail: None,
                retryable: true,
            })?;
            if let Some(app_id) = &app_id
                && let Some((existing_id, _)) = inner.records.iter().find(|(_, record)| {
                    record.owner == owner
                        && record.app_id.as_deref() == Some(app_id.as_str())
                        && !record.state.is_terminal()
                })
            {
                return Err(AppAccessError::Action {
                    code: "operation-in-progress".to_owned(),
                    detail: Some(existing_id.clone()),
                    retryable: true,
                });
            }
            let record = OperationRecord {
                owner,
                app_id,
                title,
                kind,
                state: AppOperationState::Running,
                stage: AppOperationStage::Queued,
                progress: 0,
                detail: None,
                started_at,
                finished_at: None,
                result: None,
                error: None,
                log: vec![AppOperationLogEntry {
                    at: started_at,
                    stage: AppOperationStage::Queued,
                    progress: 0,
                    detail: None,
                }],
            };
            let snapshot = record.snapshot(&id);
            inner.records.insert(id.clone(), record);
            inner.order.push_back(id.clone());
            while inner.order.len() > 128 {
                let Some(oldest) = inner.order.front().cloned() else {
                    break;
                };
                if inner
                    .records
                    .get(&oldest)
                    .is_some_and(|record| record.state.is_terminal())
                {
                    inner.order.pop_front();
                    inner.records.remove(&oldest);
                } else {
                    break;
                }
            }
            snapshot
        };
        self.publish(&snapshot);
        let reporter = AppOperationReporter {
            manager: Arc::clone(self),
            id: id.clone(),
            owner,
        };
        let manager = Arc::clone(self);
        let task_id = id.clone();
        std::thread::Builder::new()
            .name("rumahl-app-operation".to_owned())
            .spawn(move || match task(reporter) {
                Ok(result) => manager.complete(&task_id, result),
                Err(error) => manager.fail(&task_id, AppOperationFailure::from_access_error(error)),
            })
            .map_err(|_| {
                self.fail(
                    &id,
                    AppOperationFailure::new("operation-start-failed", None, true),
                );
                AppAccessError::Action {
                    code: "operation-start-failed".to_owned(),
                    detail: None,
                    retryable: true,
                }
            })?;
        Ok(snapshot)
    }

    fn update(
        &self,
        id: &str,
        stage: Option<AppOperationStage>,
        progress: Option<u8>,
        detail: Option<String>,
    ) {
        let snapshot = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            let Some(record) = inner.records.get_mut(id) else {
                return;
            };
            if record.state.is_terminal() {
                return;
            }
            let next_stage = stage.unwrap_or(record.stage);
            let mut next_progress = record.progress;
            if let Some(stage) = stage {
                next_progress = next_progress.max(stage.baseline_progress());
            }
            if let Some(progress) = progress {
                next_progress = next_progress.max(progress.min(99));
            }
            if next_progress == 100 {
                next_progress = 99;
            }
            let next_detail = match detail {
                Some(detail) => {
                    let detail: String = detail
                        .chars()
                        .map(|character| {
                            if character.is_control() {
                                ' '
                            } else {
                                character
                            }
                        })
                        .take(200)
                        .collect();
                    let detail = detail.trim();
                    (!detail.is_empty()).then(|| detail.to_owned())
                }
                None if stage.is_some() => None,
                None => record.detail.clone(),
            };
            if record.stage == next_stage
                && record.progress == next_progress
                && record.detail == next_detail
            {
                return;
            }
            let notable = record.stage != next_stage
                || record.detail != next_detail
                || record.progress / 5 != next_progress / 5
                || next_progress == 99;
            record.stage = next_stage;
            record.progress = next_progress;
            record.detail = next_detail.clone();
            if notable {
                record.log.push(AppOperationLogEntry {
                    at: now_seconds(),
                    stage: next_stage,
                    progress: next_progress,
                    detail: next_detail,
                });
                if record.log.len() > 64 {
                    let excess = record.log.len() - 64;
                    record.log.drain(..excess);
                }
            }
            record.snapshot(id)
        };
        self.publish(&snapshot);
    }

    fn stage(&self, id: &str, stage: AppOperationStage) {
        self.update(id, Some(stage), None, None);
    }

    fn progress(&self, id: &str, progress: u8, detail: Option<String>) {
        self.update(id, None, Some(progress), detail);
    }

    fn apply_progress(&self, id: &str, update: AppProgressUpdate) {
        self.update(id, Some(update.stage), Some(update.progress), update.detail);
    }

    fn complete(&self, id: &str, result: Option<Value>) {
        let snapshot = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            let Some(record) = inner.records.get_mut(id) else {
                return;
            };
            record.state = AppOperationState::Succeeded;
            record.stage = AppOperationStage::Completed;
            record.progress = 100;
            record.detail = None;
            record.finished_at = Some(now_seconds());
            record.log.push(AppOperationLogEntry {
                at: record.finished_at.unwrap_or_else(now_seconds),
                stage: AppOperationStage::Completed,
                progress: 100,
                detail: None,
            });
            if record.log.len() > 64 {
                let excess = record.log.len() - 64;
                record.log.drain(..excess);
            }
            record.result = result;
            record.app_id = record.app_id.clone().or_else(|| {
                record
                    .result
                    .as_ref()
                    .and_then(|value| value.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            record.title = record.title.clone().or_else(|| {
                record
                    .result
                    .as_ref()
                    .and_then(|value| value.get("title"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            record.snapshot(id)
        };
        self.publish(&snapshot);
        if !matches!(
            snapshot.kind,
            AppOperationKind::Start | AppOperationKind::Stop
        ) {
            self.events.publish_all(ShellEvent::app_catalog_changed());
        }
        self.events.publish_all(ShellEvent::state_changed());
    }

    fn fail(&self, id: &str, error: AppOperationFailure) {
        let snapshot = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            let Some(record) = inner.records.get_mut(id) else {
                return;
            };
            record.state = AppOperationState::Failed;
            record.stage = AppOperationStage::Failed;
            record.finished_at = Some(now_seconds());
            record.log.push(AppOperationLogEntry {
                at: record.finished_at.unwrap_or_else(now_seconds),
                stage: AppOperationStage::Failed,
                progress: record.progress,
                detail: log_detail(error.detail.as_deref()).or_else(|| Some(error.code.clone())),
            });
            if record.log.len() > 64 {
                let excess = record.log.len() - 64;
                record.log.drain(..excess);
            }
            record.error = Some(error);
            record.snapshot(id)
        };
        self.publish(&snapshot);
        self.events.publish_all(ShellEvent::state_changed());
    }

    fn publish(&self, snapshot: &AppOperationSnapshot) {
        if snapshot.state.is_terminal() {
            let code = snapshot
                .error
                .as_ref()
                .map(|error| error.code.as_str())
                .unwrap_or("none");
            let priority = if snapshot.error.is_some() {
                "<3>"
            } else {
                "<6>"
            };
            eprintln!(
                "{priority}app-operation id={} app={} action={} result={} code={}",
                snapshot.id,
                snapshot.app_id.as_deref().unwrap_or("-"),
                snapshot.kind.as_str(),
                snapshot.state.as_str(),
                code,
            );
        }

        let event = ShellEvent::app_operation(
            &snapshot.id,
            snapshot.app_id.as_deref(),
            snapshot.kind.as_str(),
            snapshot.state.as_str(),
            snapshot.stage.as_str(),
            Some(snapshot.progress),
            snapshot.detail.as_deref(),
            snapshot.error.as_ref().map(|error| error.code.as_str()),
            snapshot
                .error
                .as_ref()
                .and_then(|error| error.detail.as_deref()),
        )
        .unwrap_or_else(|_| {
            ShellEvent::app_operation(
                &snapshot.id,
                snapshot.app_id.as_deref(),
                snapshot.kind.as_str(),
                snapshot.state.as_str(),
                snapshot.stage.as_str(),
                Some(snapshot.progress),
                None,
                Some("operation-failed"),
                None,
            )
            .expect("fallback operation event is bounded")
        });
        let owner = self
            .inner
            .lock()
            .ok()
            .and_then(|inner| inner.records.get(&snapshot.id).map(|record| record.owner));
        if let Some(owner) = owner {
            self.events.publish_user(owner, event);
        }
    }

    pub fn get(&self, owner: UserId, id: &str) -> Option<AppOperationSnapshot> {
        let inner = self.inner.lock().ok()?;
        let record = inner.records.get(id)?;
        (record.owner == owner).then(|| record.snapshot(id))
    }

    pub fn list(&self, owner: UserId) -> Vec<AppOperationSnapshot> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let mut snapshots: Vec<_> = inner
            .records
            .iter()
            .filter(|(_, record)| record.owner == owner)
            .map(|(id, record)| record.snapshot(id))
            .collect();
        snapshots.sort_by_key(|right| std::cmp::Reverse(right.started_at));
        snapshots.truncate(64);
        snapshots
    }
}

#[derive(Clone)]
pub struct AppOperationReporter {
    manager: Arc<AppOperationManager>,
    id: String,
    owner: UserId,
}

impl AppOperationReporter {
    pub fn stage(&self, stage: AppOperationStage) {
        self.manager.stage(&self.id, stage);
    }

    pub fn progress(&self, progress: u8, detail: Option<String>) {
        self.manager.progress(&self.id, progress, detail);
    }

    pub fn update(&self, update: AppProgressUpdate) {
        self.manager.apply_progress(&self.id, update);
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn owner(&self) -> UserId {
        self.owner
    }
}

pub fn imported_result(app: &ImportedApp) -> Value {
    json!({
        "importVersion": 1,
        "id": app.id,
        "installationId": app.installation_id.to_string(),
        "title": app.title,
        "version": app.version,
    })
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
