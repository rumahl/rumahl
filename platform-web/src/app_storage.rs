//! Dynamic per-app storage budgets.
//!
//! App data lives on the persistent data volume. Instead of a fixed 16 GiB
//! wall that an app can silently outgrow, the effective budget follows the
//! live filesystem: every byte an app uses plus the currently usable free
//! space, after reserving a small slice for rumahl OS and page cache. Growing
//! the data volume (online grow-data) therefore raises the budget immediately.
//! A configured policy value is a minimum floor, never a forgotten blocker.
use std::path::Path;

/// Keep at least 512 MiB, at most 4 GiB (or 5 % of the volume) free for the OS.
pub const MIN_STORAGE_RESERVE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_STORAGE_RESERVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const STORAGE_RESERVE_DENOMINATOR: u64 = 20;

/// Free space kept outside every app's budget on a volume of `total` bytes.
pub fn storage_reserved_bytes(total: u64) -> u64 {
    let total = total.max(1);
    (total / STORAGE_RESERVE_DENOMINATOR)
        .clamp(MIN_STORAGE_RESERVE_BYTES, MAX_STORAGE_RESERVE_BYTES)
        .min(total / 2)
}

/// Dynamic budget an app may use at this moment: what it already stores plus
/// the free space that is not reserved by the OS. It never shrinks below the
/// app's current usage, so a full disk cannot block files that already exist.
pub fn dynamic_app_storage_quota(total: u64, available: u64, used: u64) -> u64 {
    let reserve = storage_reserved_bytes(total);
    let usable_free = available.saturating_sub(reserve);
    used.saturating_add(usable_free)
}

/// Effective quota for a configured policy value. `configured == 0` means the
/// policy store could not be read and keeps enforcement fail-closed. Otherwise
/// the dynamic filesystem budget is used, with the configured value as floor.
pub fn effective_app_storage_quota(configured: u64, total: u64, available: u64, used: u64) -> u64 {
    if configured == 0 {
        return 0;
    }
    let dynamic = dynamic_app_storage_quota(total, available, used);
    if configured >= rumahl_core::UNLIMITED_QUOTA_BYTES {
        return dynamic;
    }
    dynamic.max(configured)
}

/// Resolves the effective quota from live filesystem statistics for `root`.
/// Falls back to the configured value when `df` is unavailable (for example in
/// restricted development environments).
pub fn effective_app_storage_quota_at(root: &Path, configured: u64, used: u64) -> u64 {
    if configured == 0 {
        return 0;
    }
    match crate::sensors::storage_totals(root) {
        Some((total, available)) => effective_app_storage_quota(configured, total, available, used),
        None => {
            if configured >= rumahl_core::UNLIMITED_QUOTA_BYTES {
                dynamic_app_storage_quota(0, 0, used)
            } else {
                configured
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn os_reserve_scales_and_stays_bounded() {
        assert_eq!(storage_reserved_bytes(2 * GIB), 512 * 1024 * 1024);
        assert_eq!(storage_reserved_bytes(20 * GIB), GIB);
        assert_eq!(storage_reserved_bytes(100 * GIB), 4 * GIB);
        assert_eq!(storage_reserved_bytes(GIB), 512 * 1024 * 1024);
    }

    #[test]
    fn dynamic_budget_allows_large_apps_and_follows_free_space() {
        // A 100 GiB volume with 80 GiB free and 20 GiB used by this app:
        // 4 GiB OS reserve leaves a 96 GiB budget, well above 16 GiB.
        let quota = dynamic_app_storage_quota(100 * GIB, 80 * GIB, 20 * GIB);
        assert_eq!(quota, 96 * GIB);
        assert!(quota > 16 * GIB);

        // Freeing other data immediately raises the budget relative to usage.
        let larger = dynamic_app_storage_quota(100 * GIB, 90 * GIB, 6 * GIB);
        assert_eq!(larger, 92 * GIB);

        // Low configured policy values are a floor, not a forgotten blocker.
        assert_eq!(
            effective_app_storage_quota(16 * GIB, 100 * GIB, 80 * GIB, 20 * GIB),
            96 * GIB
        );
        // A higher configured value is kept as the ceiling.
        assert_eq!(
            effective_app_storage_quota(200 * GIB, 100 * GIB, 80 * GIB, 20 * GIB),
            200 * GIB
        );
    }

    #[test]
    fn unlimited_default_uses_the_dynamic_disk_budget() {
        let unlimited = rumahl_core::UNLIMITED_QUOTA_BYTES;
        assert_eq!(
            effective_app_storage_quota(unlimited, 100 * GIB, 80 * GIB, 20 * GIB),
            96 * GIB
        );
    }

    #[test]
    fn full_disk_never_goes_below_current_usage_and_unavailable_policy_blocks() {
        // Available space below the OS reserve leaves no extra budget; the
        // already stored data stays valid instead of producing a negative cap.
        assert_eq!(
            dynamic_app_storage_quota(100 * GIB, GIB, 20 * GIB),
            20 * GIB
        );
        // An unreadable policy resolves to zero and stays fail-closed.
        assert_eq!(
            effective_app_storage_quota(0, 100 * GIB, 80 * GIB, 20 * GIB),
            0
        );
    }
}
