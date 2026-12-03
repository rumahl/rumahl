//! Host sensors: load, memory, temperature and uptime, with severity levels.
//!
//! Read on Linux from `/proc` and `/sys`; other platforms report `unknown` so
//! the recovery hub still renders. Values are best-effort and never fail.

use serde::Serialize;

#[derive(Serialize)]
pub struct Metric {
    pub id: &'static str,
    pub label: &'static str,
    pub value: f64,
    pub unit: &'static str,
    pub level: &'static str,
}

#[derive(Serialize)]
pub struct Sensors {
    #[serde(rename = "sensorsVersion")]
    pub version: u8,
    pub host: Option<String>,
    pub uptime: Option<f64>,
    pub cores: usize,
    pub level: &'static str,
    pub at: u64,
    pub metrics: Vec<Metric>,
}

fn level_for(value: f64, warn: f64, error: f64) -> &'static str {
    if value >= error {
        "error"
    } else if value >= warn {
        "warning"
    } else {
        "information"
    }
}

fn worst<'a>(levels: impl IntoIterator<Item = &'a str>) -> &'static str {
    let mut result = "information";
    for level in levels {
        result = match (result, level) {
            (_, "error") => "error",
            ("error", _) => "error",
            (_, "warning") => "warning",
            ("warning", _) => "warning",
            _ => result,
        };
    }
    result
}

fn read_loadavg() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/loadavg").ok()?;
    text.split_whitespace().next()?.parse().ok()
}

fn read_meminfo() -> Option<(f64, f64)> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut total = None;
    let mut available = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("MemTotal:") => total = parts.next().and_then(|v| v.parse::<f64>().ok()),
            Some("MemAvailable:") => available = parts.next().and_then(|v| v.parse::<f64>().ok()),
            _ => {}
        }
    }
    Some((total?, available.unwrap_or(0.0)))
}

fn read_uptime() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    text.split_whitespace().next()?.parse().ok()
}

fn read_temperature() -> Option<f64> {
    for zone in 0..8 {
        let path = format!("/sys/class/thermal/thermal_zone{zone}/temp");
        if let Ok(text) = std::fs::read_to_string(path)
            && let Ok(milli) = text.trim().parse::<f64>()
        {
            return Some(milli / 1000.0);
        }
    }
    None
}

fn read_hostname() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[derive(Serialize)]
pub struct Storage {
    #[serde(rename = "recoveryVersion")]
    pub version: u8,
    pub mount: Option<String>,
    pub total: Option<u64>,
    pub used: Option<u64>,
    pub available: Option<u64>,
    pub percent: Option<f64>,
    pub level: &'static str,
    /// One entry per fixed path the OS exposes in Settings. Duplicate mounts
    /// (for example `/home` and `/apps`) are intentional: the page names the
    /// path, not the device.
    pub mounts: Vec<StorageMount>,
    /// Bounded directory sizes for state that is not a mount of its own.
    pub directories: Vec<StorageDirectory>,
}

#[derive(Serialize)]
pub struct StorageMount {
    pub id: &'static str,
    pub label: &'static str,
    pub path: &'static str,
    pub mount: Option<String>,
    pub total: Option<u64>,
    pub used: Option<u64>,
    pub available: Option<u64>,
    pub percent: Option<f64>,
    pub level: &'static str,
}

#[derive(Serialize)]
pub struct StorageDirectory {
    pub id: &'static str,
    pub label: &'static str,
    pub path: &'static str,
    pub bytes: Option<u64>,
}

const STORAGE_PATHS: &[(&str, &str, &str)] = &[
    ("root", "System", "/"),
    ("accounts", "Account data", "/home"),
    ("apps", "App data", "/apps"),
];

const STORAGE_DIRECTORIES: &[(&str, &str, &str)] = &[
    (
        "images",
        "Container images",
        "/var/lib/rumahl-runtime-images",
    ),
    ("state", "Platform state", "/var/lib/rumahl"),
    (
        "updates",
        "System updates",
        "/var/lib/rumahl/system-updates",
    ),
];

fn parse_df(
    text: &str,
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> Option<StorageMount> {
    let fields: Vec<&str> = text.lines().nth(1)?.split_whitespace().collect();
    if fields.len() < 6 {
        return None;
    }
    let total_kb: u64 = fields[1].parse().unwrap_or(0);
    let used_kb: u64 = fields[2].parse().unwrap_or(0);
    let available_kb: u64 = fields[3].parse().unwrap_or(0);
    let percent = if total_kb > 0 {
        used_kb as f64 / total_kb as f64 * 100.0
    } else {
        0.0
    };
    Some(StorageMount {
        id,
        label,
        path,
        mount: Some(fields[5].to_owned()),
        total: Some(total_kb * 1024),
        used: Some(used_kb * 1024),
        available: Some(available_kb * 1024),
        percent: Some((percent * 10.0).round() / 10.0),
        level: level_for(percent, 75.0, 90.0),
    })
}

fn df_mount(id: &'static str, label: &'static str, path: &'static str) -> Option<StorageMount> {
    let output = std::process::Command::new("df")
        .arg("-Pk")
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    parse_df(&text, id, label, path)
}

fn parse_du(text: &str) -> Option<u64> {
    let kb: u64 = text.split_whitespace().next()?.parse().ok()?;
    Some(kb * 1024)
}

/// Root-owned directories the unprivileged platform cannot size itself. The
/// broker returns bytes only; an unavailable broker falls back to `du`.
fn broker_directories() -> Vec<StorageDirectory> {
    let Ok(value) = crate::host_config::request(&serde_json::json!({"op": "storage-usage"})) else {
        return Vec::new();
    };
    let Some(items) = value.get("directories").and_then(|items| items.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let (id, label, path) = match item.get("id")?.as_str()? {
                "images" => (
                    "images",
                    "Container images",
                    "/var/lib/rumahl-runtime-images",
                ),
                "state" => ("state", "Platform state", "/var/lib/rumahl"),
                "updates" => (
                    "updates",
                    "System updates",
                    "/var/lib/rumahl/system-updates",
                ),
                _ => return None,
            };
            Some(StorageDirectory {
                id,
                label,
                path,
                bytes: item.get("bytes")?.as_u64(),
            })
        })
        .collect()
}

fn directory_size(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> Option<StorageDirectory> {
    let output = std::process::Command::new("du")
        .arg("-sk")
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(StorageDirectory {
        id,
        label,
        path,
        bytes: parse_du(&text),
    })
}

/// Disk usage of the root filesystem plus the fixed paths shown in Settings
/// (best-effort, via `df` and `du` on Linux).
pub fn read_storage() -> Storage {
    let mounts: Vec<StorageMount> = STORAGE_PATHS
        .iter()
        .filter_map(|(id, label, path)| df_mount(id, label, path))
        .collect();
    let root = mounts.first();
    let level = if mounts.is_empty() {
        "information"
    } else {
        worst(mounts.iter().map(|mount| mount.level))
    };
    let mut directories = broker_directories();
    if directories.is_empty() {
        directories = STORAGE_DIRECTORIES
            .iter()
            .filter_map(|(id, label, path)| directory_size(id, label, path))
            .collect();
    }
    Storage {
        version: 1,
        mount: root.and_then(|mount| mount.mount.clone()),
        total: root.and_then(|mount| mount.total),
        used: root.and_then(|mount| mount.used),
        available: root.and_then(|mount| mount.available),
        percent: root.and_then(|mount| mount.percent),
        level,
        mounts,
        directories,
    }
}

pub fn read_sensors() -> Sensors {
    let cores = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1);
    let mut metrics = Vec::new();
    if let Some((total, available)) = read_meminfo()
        && total > 0.0
    {
        let used = (total - available) / total * 100.0;
        metrics.push(Metric {
            id: "memory",
            label: "Memory",
            value: (used * 10.0).round() / 10.0,
            unit: "%",
            level: level_for(used, 75.0, 90.0),
        });
    }
    if let Some(load) = read_loadavg() {
        // Load relative to the core count, as a percentage.
        let percent = load / cores as f64 * 100.0;
        metrics.push(Metric {
            id: "cpu",
            label: "CPU load",
            value: (percent * 10.0).round() / 10.0,
            unit: "%",
            level: level_for(percent, 100.0, 150.0),
        });
    }
    if let Some(temperature) = read_temperature() {
        metrics.push(Metric {
            id: "temperature",
            label: "Temperature",
            value: (temperature * 10.0).round() / 10.0,
            unit: "°C",
            level: level_for(temperature, 70.0, 85.0),
        });
    }
    Sensors {
        version: 1,
        host: read_hostname(),
        uptime: read_uptime(),
        cores,
        level: worst(metrics.iter().map(|metric| metric.level)),
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or(0),
        metrics,
    }
}

#[derive(Serialize)]
pub struct DiskDevice {
    pub name: String,
    pub kind: String,
    pub size: u64,
    pub mount: Option<String>,
    pub fstype: Option<String>,
    pub model: Option<String>,
    pub percent: Option<f64>,
    pub level: &'static str,
}

fn flatten_blockdevices(node: &serde_json::Value, out: &mut Vec<DiskDevice>) {
    let string = |key: &str| {
        node.get(key)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    };
    let percent =
        string("fsuse%").and_then(|value| value.trim_end_matches('%').trim().parse::<f64>().ok());
    out.push(DiskDevice {
        name: string("name").unwrap_or_default(),
        kind: string("type").unwrap_or_default(),
        size: node
            .get("size")
            .and_then(|value| value.as_u64())
            .unwrap_or(0),
        mount: string("mountpoint").filter(|value| !value.is_empty()),
        fstype: string("fstype").filter(|value| !value.is_empty()),
        model: string("model")
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        percent,
        level: level_for(percent.unwrap_or(0.0), 75.0, 90.0),
    });
    if let Some(children) = node.get("children").and_then(|value| value.as_array()) {
        for child in children {
            flatten_blockdevices(child, out);
        }
    }
}

/// Block devices and partitions (best-effort, via `lsblk -J` on Linux).
pub fn read_disks() -> Vec<DiskDevice> {
    let mut devices = Vec::new();
    if let Ok(output) = std::process::Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,TYPE,SIZE,MOUNTPOINT,FSTYPE,MODEL,FSUSE%",
        ])
        .output()
        && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout)
        && let Some(list) = json.get("blockdevices").and_then(|value| value.as_array())
    {
        for device in list {
            flatten_blockdevices(device, &mut devices);
        }
    }
    devices
}

/// Runs a SMART self-test on a device (best-effort; needs `smartctl` + access).
pub fn run_disk_test(name: &str, test: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
    {
        return false;
    }
    let test = if test == "long" { "long" } else { "short" };
    std::process::Command::new("smartctl")
        .args(["-t", test, &format!("/dev/{name}")])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_df_rows_into_byte_values() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda2 100000 25000 75000 25% /\n";
        let mount = parse_df(text, "root", "System", "/").unwrap();
        assert_eq!(mount.mount.as_deref(), Some("/"));
        assert_eq!(mount.total, Some(100_000 * 1024));
        assert_eq!(mount.used, Some(25_000 * 1024));
        assert_eq!(mount.available, Some(75_000 * 1024));
        assert_eq!(mount.percent, Some(25.0));
        assert_eq!(mount.level, "information");
    }

    #[test]
    fn df_warns_and_errors_at_the_expected_thresholds() {
        let warn = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda2 100 80 20 80% /data\n";
        assert_eq!(
            parse_df(warn, "apps", "App data", "/apps").unwrap().level,
            "warning"
        );
        let error = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda2 100 95 5 95% /data\n";
        assert_eq!(
            parse_df(error, "apps", "App data", "/apps").unwrap().level,
            "error"
        );
    }

    #[test]
    fn parses_du_output_into_bytes() {
        assert_eq!(
            parse_du("42\t/var/lib/rumahl-runtime-images\n"),
            Some(42 * 1024)
        );
        assert_eq!(parse_du(""), None);
        assert_eq!(parse_du("not-a-size path"), None);
    }
}
