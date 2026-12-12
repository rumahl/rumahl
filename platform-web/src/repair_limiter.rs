//! Collapse repeated crash reports without blocking manual recovery.
use rumahl_core::InstallationId;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const COOLDOWN: Duration = Duration::from_secs(60);
const MAX_ACTIVE: usize = 4;
const MAX_TRACKED: usize = 128;

#[derive(Default)]
pub(crate) struct RepairLimiter {
    // None marks an active repair. Completed attempts retain their end time.
    attempts: Mutex<HashMap<InstallationId, Option<Instant>>>,
}

impl RepairLimiter {
    pub(crate) fn begin(self: &Arc<Self>, id: InstallationId) -> Option<Repair> {
        self.begin_at(id, Instant::now())
    }

    fn begin_at(self: &Arc<Self>, id: InstallationId, now: Instant) -> Option<Repair> {
        let mut attempts = self.attempts.lock().ok()?;
        attempts.retain(|_, end| end.is_none_or(|end| now.duration_since(end) < COOLDOWN));
        if attempts.contains_key(&id)
            || attempts.len() >= MAX_TRACKED
            || attempts.values().filter(|end| end.is_none()).count() >= MAX_ACTIVE
        {
            return None;
        }
        attempts.insert(id, None);
        Some(Repair {
            limiter: self.clone(),
            id,
            denied: false,
        })
    }
}

pub(crate) struct Repair {
    limiter: Arc<RepairLimiter>,
    id: InstallationId,
    denied: bool,
}

impl Repair {
    // A caller without access must not start a cooldown for another user.
    pub(crate) fn denied(&mut self) {
        self.denied = true;
    }
}

impl Drop for Repair {
    fn drop(&mut self) {
        if let Ok(mut attempts) = self.limiter.attempts.lock() {
            if self.denied {
                attempts.remove(&self.id);
            } else {
                attempts.insert(self.id, Some(Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_starts_when_the_worker_finishes_and_expires() {
        let limiter = Arc::new(RepairLimiter::default());
        let id = InstallationId::new();
        let worker = limiter.begin(id).unwrap();
        assert!(limiter.begin_at(id, Instant::now() + COOLDOWN).is_none());
        drop(worker);
        assert!(limiter.begin(id).is_none());
        assert!(limiter.begin(InstallationId::new()).is_some());
        assert!(limiter.begin_at(id, Instant::now() + COOLDOWN).is_some());
    }

    #[test]
    fn bounds_parallel_work_and_releases_denied_attempts() {
        let limiter = Arc::new(RepairLimiter::default());
        let mut active: Vec<_> = (0..MAX_ACTIVE)
            .map(|_| limiter.begin(InstallationId::new()).unwrap())
            .collect();
        assert!(limiter.begin(InstallationId::new()).is_none());
        let mut denied = active.pop().unwrap();
        let id = denied.id;
        denied.denied();
        drop(denied);
        assert!(limiter.begin(id).is_some());
    }
}
