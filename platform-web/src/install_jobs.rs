//! OS-owned install jobs.
//!
//! Installing an app is a platform operation, not a browser request: the job
//! lives in the platform process, keeps running when the shell window closes
//! (or the whole shell reloads) and reports its progress to any client that
//! asks for it. Consent for container/native packages parks the job until the
//! user confirms the exact preview.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rumahl_core::UserId;
use serde_json::{Value, json};

use crate::apps::{PackagePreviewResponse, PackageUploadFile};

/// How long a finished/failed job stays queryable for late pollers.
const KEEP_FINISHED: Duration = Duration::from_secs(120);
/// Progress ranges per phase: download 4–70, install 82–96, done 100.
const DOWNLOAD_FLOOR: u32 = 4;
const DOWNLOAD_CEILING: u32 = 70;
const INSTALL_FLOOR: u32 = 82;
const INSTALL_CEILING: u32 = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallPhase {
    Queued,
    Downloading,
    Verifying,
    Installing,
    ConsentRequired,
    Done,
    Failed,
}

impl InstallPhase {
    pub fn key(self) -> &'static str {
        match self {
            InstallPhase::Queued => "queued",
            InstallPhase::Downloading => "downloading",
            InstallPhase::Verifying => "verifying",
            InstallPhase::Installing => "installing",
            InstallPhase::ConsentRequired => "consent-required",
            InstallPhase::Done => "done",
            InstallPhase::Failed => "failed",
        }
    }

    pub fn active(self) -> bool {
        matches!(
            self,
            InstallPhase::Queued
                | InstallPhase::Downloading
                | InstallPhase::Verifying
                | InstallPhase::Installing
                | InstallPhase::ConsentRequired
        )
    }
}

pub struct InstallJob {
    pub id: String,
    pub user: UserId,
    pub app_id: String,
    pub title: String,
    pub version: String,
    /// The app id the user asked for; the signed manifest must match it.
    pub expected_id: Option<String>,
    pub phase: InstallPhase,
    pub error: Option<String>,
    pub preview: Option<PackagePreviewResponse>,
    pub files: Option<Vec<PackageUploadFile>>,
    pub origin: Option<String>,
    /// OS-initiated update: no session, provider enforces update-only.
    pub system: bool,
    /// The user allows compatible container services to use an installed
    /// shared provider instead of a private copy.
    pub share_services: bool,
    pub install_started: Option<Instant>,
    pub finished: Option<Instant>,
    pub download_total: Option<u64>,
    pub downloaded: u64,
    pub certificate: Option<(String, String)>,
}

impl InstallJob {
    fn percent(&self) -> u32 {
        let ease = |floor: u32, ceiling: u32, seconds: f64, elapsed: f64| {
            let eased =
                floor as f64 + (ceiling - floor) as f64 * (1.0 - (-elapsed / seconds).exp());
            eased.round().clamp(floor as f64, ceiling as f64) as u32
        };
        match self.phase {
            InstallPhase::Queued => 2,
            InstallPhase::Downloading => match self.download_total.filter(|total| *total > 0) {
                Some(total) => {
                    let ratio = (self.downloaded as f64 / total as f64).clamp(0.0, 1.0);
                    DOWNLOAD_FLOOR
                        + ((DOWNLOAD_CEILING - DOWNLOAD_FLOOR) as f64 * ratio).round() as u32
                }
                None => ease(
                    DOWNLOAD_FLOOR,
                    DOWNLOAD_CEILING,
                    10.0,
                    self.install_started
                        .map(|started| started.elapsed().as_secs_f64())
                        .unwrap_or(0.0),
                ),
            },
            // The manifest and signature are checked after the download; the
            // provider reports no byte progress for the install itself.
            InstallPhase::Verifying => 76,
            InstallPhase::ConsentRequired => 80,
            InstallPhase::Installing => ease(
                INSTALL_FLOOR,
                INSTALL_CEILING,
                6.0,
                self.install_started
                    .map(|started| started.elapsed().as_secs_f64())
                    .unwrap_or(0.0),
            ),
            InstallPhase::Done => 100,
            InstallPhase::Failed => 0,
        }
    }

    pub fn view(&self) -> Value {
        let mut value = json!({
            "installVersion": 1,
            "id": self.id,
            "appId": self.app_id,
            "title": self.title,
            "version": self.version,
            "state": self.phase.key(),
            "percent": self.percent(),
        });
        if let Some(error) = &self.error {
            value["error"] = json!(error);
        }
        if let Some(origin) = &self.origin {
            value["origin"] = json!(origin);
        }
        if let Some((host, fingerprint)) = &self.certificate {
            value["certificate"] = json!({ "host": host, "fingerprint": fingerprint });
        }
        if let Some(preview) = &self.preview
            && let Ok(preview) = serde_json::to_value(preview)
        {
            value["preview"] = preview;
        }
        value
    }
}

pub struct InstallJobs {
    jobs: Mutex<HashMap<String, InstallJob>>,
    sequence: AtomicU64,
}

impl Default for InstallJobs {
    fn default() -> Self {
        Self::new()
    }
}

impl InstallJobs {
    pub fn new() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            sequence: AtomicU64::new(1),
        }
    }

    pub fn create(&self, user: UserId, origin: Option<String>, system: bool) -> String {
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        let id = format!("install-{}-{sequence}", std::process::id());
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.retain(|_, job| {
                job.finished
                    .map(|finished| finished.elapsed() < KEEP_FINISHED)
                    .unwrap_or(true)
            });
            jobs.insert(
                id.clone(),
                InstallJob {
                    id: id.clone(),
                    user,
                    app_id: String::new(),
                    title: String::new(),
                    version: String::new(),
                    expected_id: None,
                    phase: InstallPhase::Queued,
                    error: None,
                    preview: None,
                    files: None,
                    origin,
                    system,
                    share_services: true,
                    install_started: None,
                    finished: None,
                    download_total: None,
                    downloaded: 0,
                    certificate: None,
                },
            );
        }
        id
    }

    pub fn share_services(&self, id: &str, user: UserId) -> Option<bool> {
        self.jobs
            .lock()
            .ok()?
            .get(id)
            .filter(|job| job.user == user)
            .map(|job| job.share_services)
    }

    pub fn attach(&self, id: &str, user: UserId, files: Vec<PackageUploadFile>) {
        if let Ok(mut jobs) = self.jobs.lock()
            && let Some(job) = jobs.get_mut(id).filter(|job| job.user == user)
        {
            job.files = Some(files);
        }
    }

    pub fn set(&self, id: &str, user: UserId, update: impl FnOnce(&mut InstallJob)) {
        if let Ok(mut jobs) = self.jobs.lock()
            && let Some(job) = jobs.get_mut(id).filter(|job| job.user == user)
        {
            update(job);
        }
    }

    pub fn view(&self, id: &str, user: UserId) -> Option<Value> {
        self.jobs
            .lock()
            .ok()?
            .get(id)
            .filter(|job| job.user == user)
            .map(InstallJob::view)
    }

    pub fn active(&self, user: UserId) -> Value {
        let Ok(jobs) = self.jobs.lock() else {
            return json!([]);
        };
        let mut views: Vec<Value> = jobs
            .values()
            .filter(|job| job.user == user && job.phase.active())
            .map(InstallJob::view)
            .collect();
        views.sort_by(|left, right| {
            left.get("id")
                .and_then(Value::as_str)
                .cmp(&right.get("id").and_then(Value::as_str))
        });
        Value::Array(views)
    }

    pub fn active_for_app(&self, user: UserId, app_id: &str) -> bool {
        self.jobs.lock().ok().is_some_and(|jobs| {
            jobs.values()
                .any(|job| job.user == user && job.app_id == app_id && job.phase.active())
        })
    }

    pub fn is_system(&self, id: &str, user: UserId) -> bool {
        self.jobs
            .lock()
            .ok()
            .and_then(|jobs| {
                jobs.get(id)
                    .filter(|job| job.user == user)
                    .map(|job| job.system)
            })
            .unwrap_or(false)
    }

    pub fn expected_id(&self, id: &str, user: UserId) -> Option<String> {
        self.jobs
            .lock()
            .ok()?
            .get(id)
            .filter(|job| job.user == user)
            .and_then(|job| job.expected_id.clone())
    }

    pub fn set_download(&self, id: &str, user: UserId, downloaded: u64, total: Option<u64>) {
        if let Ok(mut jobs) = self.jobs.lock()
            && let Some(job) = jobs.get_mut(id).filter(|job| job.user == user)
        {
            job.downloaded = downloaded;
            job.download_total = total;
        }
    }

    pub fn take_files(&self, id: &str, user: UserId) -> Option<Vec<PackageUploadFile>> {
        let mut jobs = self.jobs.lock().ok()?;
        jobs.get_mut(id)
            .filter(|job| job.user == user)
            .and_then(|job| job.files.take())
    }

    pub fn preview(&self, id: &str, user: UserId) -> Option<PackagePreviewResponse> {
        self.jobs
            .lock()
            .ok()?
            .get(id)
            .filter(|job| job.user == user)
            .and_then(|job| job.preview.clone())
    }

    pub fn phase(&self, id: &str, user: UserId) -> Option<InstallPhase> {
        self.jobs
            .lock()
            .ok()?
            .get(id)
            .filter(|job| job.user == user)
            .map(|job| job.phase)
    }

    pub fn remove(&self, id: &str, user: UserId) {
        if let Ok(mut jobs) = self.jobs.lock()
            && jobs.get(id).is_some_and(|job| job.user == user)
        {
            jobs.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{ContainerPackagePreview, NativePackagePreview, PackagePreview};

    fn preview(runtime: &str) -> PackagePreviewResponse {
        PackagePreviewResponse {
            preview_version: 1,
            token: if runtime == "web" {
                String::new()
            } else {
                "token".to_owned()
            },
            preview: PackagePreview {
                app_id: "com.example.notes".to_owned(),
                title: "Notes".to_owned(),
                version: "1.0.0".to_owned(),
                publisher_id: "com.example".to_owned(),
                signing_key_id: "key".to_owned(),
                signed: true,
                manifest_sha256: "a".repeat(64),
                runtime: runtime.to_owned(),
                lifecycle: "on-demand".to_owned(),
                installable: true,
                validation_error: None,
                permissions: Vec::new(),
                settings: Vec::new(),
                container: None::<ContainerPackagePreview>,
                native: None::<NativePackagePreview>,
                file_count: 1,
                total_bytes: 1,
                warnings: Vec::new(),
            },
        }
    }

    #[test]
    fn jobs_are_scoped_to_their_user() {
        let jobs = InstallJobs::new();
        let owner = UserId::new();
        let stranger = UserId::new();
        let id = jobs.create(owner, Some("store".to_owned()), false);
        assert!(jobs.view(&id, owner).is_some());
        assert!(jobs.view(&id, stranger).is_none());
        assert!(jobs.take_files(&id, stranger).is_none());
        jobs.remove(&id, stranger);
        assert!(jobs.view(&id, owner).is_some());
    }

    #[test]
    fn progress_follows_the_phase_and_eases_while_installing() {
        let jobs = InstallJobs::new();
        let owner = UserId::new();
        let id = jobs.create(owner, None, false);
        assert_eq!(jobs.view(&id, owner).unwrap()["percent"], 2);

        jobs.set(&id, owner, |job| job.phase = InstallPhase::Downloading);
        jobs.set_download(&id, owner, 5, Some(10));
        assert_eq!(jobs.view(&id, owner).unwrap()["percent"], 37);

        jobs.set(&id, owner, |job| job.phase = InstallPhase::Verifying);
        assert_eq!(jobs.view(&id, owner).unwrap()["percent"], 76);

        jobs.set(&id, owner, |job| job.phase = InstallPhase::ConsentRequired);
        assert_eq!(jobs.view(&id, owner).unwrap()["percent"], 80);

        jobs.set(&id, owner, |job| {
            job.phase = InstallPhase::Installing;
            job.install_started = Some(Instant::now());
        });
        let percent = jobs.view(&id, owner).unwrap()["percent"].as_u64().unwrap();
        assert!((INSTALL_FLOOR as u64..=INSTALL_CEILING as u64).contains(&percent));

        jobs.set(&id, owner, |job| {
            job.phase = InstallPhase::Done;
            job.finished = Some(Instant::now());
        });
        assert_eq!(jobs.view(&id, owner).unwrap()["percent"], 100);
    }

    #[test]
    fn active_ignores_finished_jobs_and_keeps_the_preview() {
        let jobs = InstallJobs::new();
        let owner = UserId::new();
        let id = jobs.create(owner, Some("store".to_owned()), false);
        jobs.set(&id, owner, |job| {
            job.app_id = "com.example.notes".to_owned();
            job.title = "Notes".to_owned();
            job.version = "1.0.0".to_owned();
            job.phase = InstallPhase::ConsentRequired;
            job.preview = Some(preview("container"));
        });
        let active = jobs.active(owner);
        assert_eq!(active.as_array().unwrap().len(), 1);
        let view = jobs.view(&id, owner).unwrap();
        assert_eq!(view["state"], "consent-required");
        assert_eq!(view["preview"]["preview"]["runtime"], "container");
        assert_eq!(view["title"], "Notes");

        jobs.set(&id, owner, |job| {
            job.phase = InstallPhase::Done;
            job.finished = Some(Instant::now());
        });
        assert_eq!(jobs.active(owner).as_array().unwrap().len(), 0);
    }

    #[test]
    fn files_are_handed_to_the_install_once() {
        let jobs = InstallJobs::new();
        let owner = UserId::new();
        let id = jobs.create(owner, None, false);
        jobs.attach(
            &id,
            owner,
            vec![PackageUploadFile {
                path: "package.json".to_owned(),
                bytes: vec![0],
            }],
        );
        assert!(jobs.take_files(&id, owner).is_some());
        assert!(jobs.take_files(&id, owner).is_none());
        assert!(jobs.preview(&id, owner).is_none());
        assert_eq!(jobs.phase(&id, owner), Some(InstallPhase::Queued));
    }
}
