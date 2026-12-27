//! Host sensors: load, memory, temperature and uptime, with severity levels.
//!
//! Read on Linux from `/proc` and `/sys`; other platforms report `unknown` so
//! the recovery hub still renders. Values are best-effort and never fail.

use serde::Serialize;

/// Disk usage warns late so ordinary app and image growth is not nagged about;
/// the critical notice is reserved for a volume that is genuinely nearly full.
const STORAGE_WARNING_PERCENT: f64 = 90.0;
const STORAGE_ERROR_PERCENT: f64 = 95.0;

#[derive(Serialize)]
pub struct Metric {
    pub id: &'static str,
    pub label: &'static str,
    pub value: f64,
    pub unit: &'static str,
    pub level: &'static str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NetworkRates {
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub rx_bytes_total: u64,
    pub tx_bytes_total: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DiskRates {
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    pub active_percent: Option<f64>,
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
    #[serde(rename = "coreUsage")]
    pub core_usage: Vec<f64>,
    pub network: Option<NetworkRates>,
    pub disk: Option<DiskRates>,
}

#[derive(Clone, Copy)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

struct CpuSample {
    at: std::time::Instant,
    total: CpuTimes,
    cores: Vec<CpuTimes>,
    result: Option<(f64, Vec<f64>)>,
}

static CPU_PREVIOUS: std::sync::Mutex<Option<CpuSample>> = std::sync::Mutex::new(None);

fn parse_cpu_times_fields(fields: &[&str]) -> Option<CpuTimes> {
    if fields.len() < 4 {
        return None;
    }
    let mut values = [0_u64; 8];
    for (index, value) in fields.iter().take(8).enumerate() {
        values[index] = value.parse().ok()?;
    }
    let total = values.iter().take(8).copied().sum::<u64>();
    Some(CpuTimes {
        total,
        idle: values[3].saturating_add(values[4]),
    })
}

fn parse_cpu_times(text: &str) -> Option<(CpuTimes, Vec<CpuTimes>)> {
    let mut total = None;
    let mut cores = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        if name == "cpu" {
            total = parse_cpu_times_fields(&fields.collect::<Vec<_>>());
        } else if let Some(index) = name.strip_prefix("cpu")
            && index.chars().all(|character| character.is_ascii_digit())
            && !index.is_empty()
        {
            let index = index.parse::<usize>().ok()?;
            let parsed = parse_cpu_times_fields(&fields.collect::<Vec<_>>())?;
            if cores.len() == index {
                cores.push(parsed);
            } else if index < cores.len() {
                cores[index] = parsed;
            }
        }
    }
    Some((total?, cores))
}

fn cpu_percent(previous: CpuTimes, current: CpuTimes) -> Option<f64> {
    let total = current.total.checked_sub(previous.total)?;
    if total == 0 {
        return None;
    }
    let idle = current.idle.saturating_sub(previous.idle);
    Some(((total.saturating_sub(idle)) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// Overall and per-core CPU utilisation from `/proc/stat` deltas.
fn sample_cpu_usage() -> Option<(f64, Vec<f64>)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let (total, cores) = parse_cpu_times(&text)?;
    let mut previous = CPU_PREVIOUS.lock().ok()?;
    if let Some(sample) = previous.as_ref()
        && sample.at.elapsed() < std::time::Duration::from_millis(250)
    {
        return sample.result.clone();
    }
    let result = previous.as_ref().and_then(|sample| {
        let overall = cpu_percent(sample.total, total)?;
        let per_core = cores
            .iter()
            .enumerate()
            .map(|(index, current)| {
                sample
                    .cores
                    .get(index)
                    .copied()
                    .and_then(|old| cpu_percent(old, *current))
                    .unwrap_or(0.0)
            })
            .collect::<Vec<_>>();
        Some((overall, per_core))
    });
    *previous = Some(CpuSample {
        at: std::time::Instant::now(),
        total,
        cores,
        result: result.clone(),
    });
    result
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
}

fn read_storage_at(path: &std::path::Path) -> Storage {
    let mut storage = Storage {
        version: 1,
        mount: None,
        total: None,
        used: None,
        available: None,
        percent: None,
        level: "information",
    };
    if let Ok(output) = std::process::Command::new("df")
        .arg("-Pk")
        .arg(path)
        .output()
        && let Ok(text) = String::from_utf8(output.stdout)
        && let Some(line) = text.lines().nth(1)
    {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 6 {
            let total_kb: u64 = fields[1].parse().unwrap_or(0);
            let used_kb: u64 = fields[2].parse().unwrap_or(0);
            let available_kb: u64 = fields[3].parse().unwrap_or(0);
            let percent = if total_kb > 0 {
                used_kb as f64 / total_kb as f64 * 100.0
            } else {
                0.0
            };
            storage.mount = Some(fields[5].to_owned());
            storage.total = Some(total_kb * 1024);
            storage.used = Some(used_kb * 1024);
            storage.available = Some(available_kb * 1024);
            storage.percent = Some((percent * 10.0).round() / 10.0);
            storage.level = level_for(percent, STORAGE_WARNING_PERCENT, STORAGE_ERROR_PERCENT);
        }
    }
    storage
}

/// Disk usage of the persistent data volume (`/var`: app data, user homes,
/// container images). Falls back to `/` if `/var` is not a separate mount.
pub fn read_storage() -> Storage {
    read_storage_at(std::path::Path::new("/var"))
}

/// Free bytes available on the filesystem containing `path`.
pub fn available_bytes(path: &std::path::Path) -> Option<u64> {
    read_storage_at(path).available
}

/// Total and currently available bytes of the filesystem containing `path`.
pub fn storage_totals(path: &std::path::Path) -> Option<(u64, u64)> {
    let storage = read_storage_at(path);
    Some((storage.total?, storage.available?))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformUsage {
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
}

pub fn read_platform_usage() -> PlatformUsage {
    let memory_bytes = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let rss = status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))?;
            rss.split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        });
    PlatformUsage {
        cpu_percent: sample_platform_cpu(),
        memory_bytes,
    }
}

fn sample_platform_cpu() -> Option<f64> {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    struct Sample {
        at: Instant,
        process_ticks: u64,
        host_ticks: u64,
        cpu_percent: Option<f64>,
    }
    static PREVIOUS: Mutex<Option<Sample>> = Mutex::new(None);
    let mut previous = PREVIOUS.lock().ok()?;
    if let Some(sample) = previous
        .as_ref()
        .filter(|sample| sample.at.elapsed() < Duration::from_secs(1))
    {
        return sample.cpu_percent;
    }

    let process = std::fs::read_to_string("/proc/self/stat").ok()?;
    let (_, fields) = process.rsplit_once(')')?;
    // The fields after comm start at state (field 3). Read utime and stime.
    let mut fields = fields.split_whitespace().skip(11);
    let user = fields.next()?.parse::<u64>().ok()?;
    let system = fields.next()?.parse::<u64>().ok()?;
    let process_ticks = user.checked_add(system)?;
    let host = std::fs::read_to_string("/proc/stat").ok()?;
    let mut lines = host.lines();
    // Guest time is already included in user and nice.
    let host_ticks = lines
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .try_fold(0_u64, |sum, field| sum.checked_add(field.parse().ok()?))?;
    let cores = lines
        .take_while(|line| {
            line.strip_prefix("cpu")
                .is_some_and(|suffix| suffix.starts_with(|c: char| c.is_ascii_digit()))
        })
        .count();
    let cpu_percent = previous.as_ref().and_then(|last| {
        let elapsed = host_ticks.checked_sub(last.host_ticks)?;
        let used = process_ticks.checked_sub(last.process_ticks)?;
        (elapsed > 0 && cores > 0).then(|| used as f64 / elapsed as f64 * cores as f64 * 100.0)
    });
    *previous = Some(Sample {
        at: Instant::now(),
        process_ticks,
        host_ticks,
        cpu_percent,
    });
    cpu_percent
}

#[derive(Clone, Copy)]
struct NetTotals {
    rx: u64,
    tx: u64,
}

struct NetSample {
    at: std::time::Instant,
    totals: NetTotals,
    result: Option<NetworkRates>,
}

static NET_PREVIOUS: std::sync::Mutex<Option<NetSample>> = std::sync::Mutex::new(None);

fn parse_net_totals(text: &str) -> Option<NetTotals> {
    let mut rx = 0_u64;
    let mut tx = 0_u64;
    for line in text.lines() {
        let Some((name, values)) = line.split_once(':') else {
            continue;
        };
        if name.trim() == "lo" {
            continue;
        }
        let fields: Vec<&str> = values.split_whitespace().collect();
        if fields.len() < 9 {
            continue;
        }
        rx = rx.saturating_add(fields[0].parse::<u64>().ok()?);
        tx = tx.saturating_add(fields[8].parse::<u64>().ok()?);
    }
    Some(NetTotals { rx, tx })
}

fn sample_network_rates() -> Option<NetworkRates> {
    let text = std::fs::read_to_string("/proc/net/dev").ok()?;
    let totals = parse_net_totals(&text)?;
    let mut previous = NET_PREVIOUS.lock().ok()?;
    if let Some(sample) = previous.as_ref()
        && sample.at.elapsed() < std::time::Duration::from_millis(250)
    {
        return sample.result.clone();
    }
    let result = previous.as_ref().map(|sample| {
        let elapsed = sample.at.elapsed().as_secs_f64().max(0.001);
        let rx_delta = totals.rx.saturating_sub(sample.totals.rx);
        let tx_delta = totals.tx.saturating_sub(sample.totals.tx);
        NetworkRates {
            rx_bytes_per_sec: (rx_delta as f64 / elapsed * 10.0).round() / 10.0,
            tx_bytes_per_sec: (tx_delta as f64 / elapsed * 10.0).round() / 10.0,
            rx_bytes_total: totals.rx,
            tx_bytes_total: totals.tx,
        }
    });
    *previous = Some(NetSample {
        at: std::time::Instant::now(),
        totals,
        result: result.clone(),
    });
    result
}

#[derive(Clone, Copy)]
struct DiskTotals {
    read_bytes: u64,
    write_bytes: u64,
    io_ticks_ms: u64,
}

struct DiskSample {
    at: std::time::Instant,
    totals: DiskTotals,
    result: Option<DiskRates>,
}

static DISK_PREVIOUS: std::sync::Mutex<Option<DiskSample>> = std::sync::Mutex::new(None);

fn whole_disk_name(name: &str) -> bool {
    !(name.starts_with("loop")
        || name.starts_with("ram")
        || name.starts_with("zram")
        || name.starts_with("fd")
        || name.starts_with("sr"))
        && std::path::Path::new("/sys/block").join(name).is_dir()
}

fn parse_disk_totals_with(text: &str, include: impl Fn(&str) -> bool) -> DiskTotals {
    let mut read_bytes = 0_u64;
    let mut write_bytes = 0_u64;
    let mut io_ticks_ms = 0_u64;
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 13 || !include(fields[2]) {
            continue;
        }
        let read_sectors = fields[5].parse::<u64>().unwrap_or(0);
        let write_sectors = fields[9].parse::<u64>().unwrap_or(0);
        let ticks = fields[12].parse::<u64>().unwrap_or(0);
        read_bytes = read_bytes.saturating_add(read_sectors.saturating_mul(512));
        write_bytes = write_bytes.saturating_add(write_sectors.saturating_mul(512));
        io_ticks_ms = io_ticks_ms.saturating_add(ticks);
    }
    DiskTotals {
        read_bytes,
        write_bytes,
        io_ticks_ms,
    }
}

fn parse_disk_totals(text: &str) -> DiskTotals {
    parse_disk_totals_with(text, whole_disk_name)
}

fn sample_disk_rates() -> Option<DiskRates> {
    let text = std::fs::read_to_string("/proc/diskstats").ok()?;
    let totals = parse_disk_totals(&text);
    let mut previous = DISK_PREVIOUS.lock().ok()?;
    if let Some(sample) = previous.as_ref()
        && sample.at.elapsed() < std::time::Duration::from_millis(250)
    {
        return sample.result.clone();
    }
    let result = previous.as_ref().map(|sample| {
        let elapsed = sample.at.elapsed().as_secs_f64().max(0.001);
        let elapsed_ms = sample.at.elapsed().as_secs_f64() * 1000.0;
        let read_delta = totals.read_bytes.saturating_sub(sample.totals.read_bytes);
        let write_delta = totals.write_bytes.saturating_sub(sample.totals.write_bytes);
        let tick_delta = totals.io_ticks_ms.saturating_sub(sample.totals.io_ticks_ms);
        DiskRates {
            read_bytes_per_sec: (read_delta as f64 / elapsed * 10.0).round() / 10.0,
            write_bytes_per_sec: (write_delta as f64 / elapsed * 10.0).round() / 10.0,
            active_percent: Some(if elapsed_ms > 0.0 {
                ((tick_delta as f64 / elapsed_ms * 100.0).clamp(0.0, 100.0) * 10.0).round() / 10.0
            } else {
                0.0
            }),
        }
    });
    *previous = Some(DiskSample {
        at: std::time::Instant::now(),
        totals,
        result: result.clone(),
    });
    result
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
    let cpu_sample = sample_cpu_usage();
    let core_usage = cpu_sample
        .as_ref()
        .map(|(_, per_core)| {
            per_core
                .iter()
                .take(cores)
                .map(|value| (value * 10.0).round() / 10.0)
                .collect()
        })
        .unwrap_or_default();
    let cpu_percent = cpu_sample
        .as_ref()
        .map(|(total, _)| *total)
        .or_else(|| read_loadavg().map(|load| (load / cores as f64 * 100.0).min(100.0)));
    if let Some(percent) = cpu_percent {
        metrics.push(Metric {
            id: "cpu",
            label: "CPU load",
            value: (percent * 10.0).round() / 10.0,
            unit: "%",
            level: level_for(percent, 80.0, 95.0),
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
        core_usage,
        network: sample_network_rates(),
        disk: sample_disk_rates(),
    }
}

#[derive(Serialize)]
pub struct DiskDevice {
    pub name: String,
    pub parent: Option<String>,
    pub kind: String,
    pub size: u64,
    pub mount: Option<String>,
    pub fstype: Option<String>,
    pub model: Option<String>,
    pub percent: Option<f64>,
    pub level: &'static str,
}

fn flatten_blockdevices(node: &serde_json::Value, parent: Option<&str>, out: &mut Vec<DiskDevice>) {
    let string = |key: &str| {
        node.get(key)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    };
    let percent =
        string("fsuse%").and_then(|value| value.trim_end_matches('%').trim().parse::<f64>().ok());
    let name = string("name").unwrap_or_default();
    out.push(DiskDevice {
        name: name.clone(),
        parent: parent.map(str::to_owned),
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
        level: level_for(
            percent.unwrap_or(0.0),
            STORAGE_WARNING_PERCENT,
            STORAGE_ERROR_PERCENT,
        ),
    });
    if let Some(children) = node.get("children").and_then(|value| value.as_array()) {
        for child in children {
            flatten_blockdevices(child, Some(&name), out);
        }
    }
}

fn unescape_mount(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut result = String::with_capacity(value.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && (b'0'..=b'7').contains(&bytes[index + 1])
            && (b'0'..=b'7').contains(&bytes[index + 2])
            && (b'0'..=b'7').contains(&bytes[index + 3])
        {
            let digit = |byte: u8| (byte - b'0') as u32;
            let value = digit(bytes[index + 1]) * 64
                + digit(bytes[index + 2]) * 8
                + digit(bytes[index + 3]);
            if let Some(character) = char::from_u32(value) {
                result.push(character);
                index += 4;
                continue;
            }
        }
        result.push(bytes[index] as char);
        index += 1;
    }
    result
}

/// Pure sysfs fallback for small images without util-linux/lsblk.
fn sysfs_disks() -> Vec<DiskDevice> {
    use std::collections::HashMap;
    let mut mounts: HashMap<String, (String, String)> = HashMap::new();
    if let Ok(raw) = std::fs::read_to_string("/proc/mounts") {
        for line in raw.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 3 && fields[0].starts_with("/dev/") {
                mounts
                    .entry(fields[0].to_owned())
                    .or_insert_with(|| (unescape_mount(fields[1]), fields[2].to_owned()));
            }
        }
    }
    let mut devices = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/block") else {
        return devices;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("loop")
            || name.starts_with("ram")
            || name.starts_with("zram")
            || name.starts_with("fd")
        {
            continue;
        }
        let path = entry.path();
        let kind = if path.join("partition").exists() {
            "part"
        } else {
            "disk"
        };
        let size = std::fs::read_to_string(path.join("size"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|sectors| sectors.saturating_mul(512))
            .unwrap_or(0);
        let model = std::fs::read_to_string(path.join("device/model"))
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                std::fs::read_to_string(path.join("dm/name"))
                    .ok()
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
            });
        let device_path = format!("/dev/{name}");
        let (mount, fstype) = mounts
            .get(&device_path)
            .cloned()
            .map(|(mount, fstype)| (Some(mount), Some(fstype)))
            .unwrap_or((None, None));
        let parent = if kind == "part" {
            std::fs::canonicalize(&path)
                .ok()
                .and_then(|resolved| resolved.parent()?.file_name()?.to_str().map(str::to_owned))
        } else {
            None
        };
        devices.push(DiskDevice {
            name,
            parent,
            kind: kind.to_owned(),
            size,
            mount,
            fstype,
            model,
            percent: None,
            level: "information",
        });
    }
    devices.sort_by(|left, right| left.name.cmp(&right.name));
    devices
}

/// Block devices and partitions (best-effort, via `lsblk -J`, falling back to
/// sysfs on small images without util-linux).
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
        && output.status.success()
        && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout)
        && let Some(list) = json.get("blockdevices").and_then(|value| value.as_array())
    {
        for device in list {
            flatten_blockdevices(device, None, &mut devices);
        }
    }
    if devices.is_empty() {
        devices = sysfs_disks();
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
    fn parses_overall_and_per_core_cpu_times() {
        let (total, cores) = parse_cpu_times(
            "cpu  10 2 3 20 4 1 0 0 0 0\ncpu0 5 1 1 10 2 0 0 0 0 0\ncpu1 5 1 2 10 2 1 0 0 0 0\n",
        )
        .expect("cpu times");
        assert_eq!(total.total, 40);
        assert_eq!(total.idle, 24);
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1].idle, 12);
    }

    #[test]
    fn parses_network_totals_without_loopback() {
        let totals = parse_net_totals(
            "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n eth0: 1200 4 0 0 0 0 0 0 800 3 0 0 0 0 0 0\n",
        )
        .expect("net totals");
        assert_eq!(totals.rx, 1200);
        assert_eq!(totals.tx, 800);
    }

    #[test]
    fn parses_disk_totals_for_whole_disks() {
        let totals = parse_disk_totals_with(
            "   8       0 sda 10 0 100 0 20 0 50 0 0 30 0 0 0 0 0 0 0 0 0 0\n   8       1 sda1 10 0 100 0 20 0 50 0 0 30 0 0 0 0 0 0 0 0 0 0\n",
            |name| name == "sda",
        );
        assert_eq!(totals.read_bytes, 51200);
        assert_eq!(totals.write_bytes, 25600);
        assert_eq!(totals.io_ticks_ms, 30);
    }
}
