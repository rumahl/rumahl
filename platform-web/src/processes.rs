//! Real host processes for the Activity Manager.
//!
//! Reads `/proc` on Linux and returns every visible process with its owner,
//! live CPU share (sampled between snapshots), resident memory and thread
//! count. Non-Linux hosts report an empty list instead of failing.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
struct TickSnapshot {
    total: u64,
    cores: f64,
    ticks: HashMap<u32, u64>,
}

#[derive(Clone, Debug)]
struct StatFields {
    name: String,
    state: String,
    ppid: u32,
    ticks: u64,
    threads: u32,
}

static PREVIOUS: LazyLock<Mutex<Option<(Instant, TickSnapshot)>>> =
    LazyLock::new(|| Mutex::new(None));

struct NetworkSample {
    at: Instant,
    totals: HashMap<u32, u64>,
}

static NETWORK_PREVIOUS: LazyLock<Mutex<Option<NetworkSample>>> =
    LazyLock::new(|| Mutex::new(None));

fn parse_ss_totals(text: &str) -> HashMap<u32, u64> {
    let mut totals: HashMap<u32, u64> = HashMap::new();
    let mut current_pids: Vec<u32> = Vec::new();
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            current_pids.clear();
            let mut rest = line;
            while let Some(index) = rest.find("pid=") {
                rest = &rest[index + 4..];
                let digits: String = rest
                    .chars()
                    .take_while(|character| character.is_ascii_digit())
                    .collect();
                if let Ok(pid) = digits.parse::<u32>()
                    && !current_pids.contains(&pid)
                {
                    current_pids.push(pid);
                }
            }
        } else if !current_pids.is_empty() {
            let mut bytes = 0_u64;
            for token in line.split_whitespace() {
                let value = token
                    .strip_prefix("bytes_acked:")
                    .or_else(|| token.strip_prefix("bytes_received:"))
                    .and_then(|raw| raw.parse::<u64>().ok());
                if let Some(value) = value {
                    bytes = bytes.saturating_add(value);
                }
            }
            if bytes > 0 {
                for pid in &current_pids {
                    let entry = totals.entry(*pid).or_insert(0);
                    *entry = entry.saturating_add(bytes);
                }
            }
        }
    }
    totals
}

fn read_socket_totals() -> HashMap<u32, u64> {
    let Ok(output) = std::process::Command::new("ss").args(["-tinpH"]).output() else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    parse_ss_totals(&String::from_utf8_lossy(&output.stdout))
}

fn sample_process_network() -> Option<HashMap<u32, f64>> {
    let totals = read_socket_totals();
    if totals.is_empty() {
        return None;
    }
    let now = Instant::now();
    let mut guard = match NETWORK_PREVIOUS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let rates = guard.as_ref().map(|previous| {
        let elapsed = now.duration_since(previous.at).as_secs_f64().max(0.01);
        let mut rates = HashMap::new();
        for (pid, bytes) in &totals {
            let before = previous.totals.get(pid).copied().unwrap_or(0);
            let delta = bytes.saturating_sub(before);
            rates.insert(*pid, (delta as f64 / elapsed * 10.0).round() / 10.0);
        }
        rates
    });
    *guard = Some(NetworkSample { at: now, totals });
    rates
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub display_name: String,
    pub command: String,
    pub user: String,
    pub state: String,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: u64,
    pub threads: u32,
    pub network_bytes_per_sec: Option<f64>,
    pub protected: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessSnapshot {
    pub processes_version: u8,
    pub at: u64,
    pub count: usize,
    pub processes: Vec<ProcessInfo>,
}

fn parse_stat(text: &str) -> Option<StatFields> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close <= open {
        return None;
    }
    let name = text[open + 1..close].trim().to_owned();
    let fields: Vec<&str> = text[close + 1..].split_whitespace().collect();
    if fields.len() < 18 {
        return None;
    }
    let user = fields[11].parse::<u64>().ok()?;
    let system = fields[12].parse::<u64>().ok()?;
    Some(StatFields {
        name: name.chars().take(128).collect(),
        state: fields[0].chars().next().unwrap_or('?').to_string(),
        ppid: fields[1].parse().ok()?,
        ticks: user.saturating_add(system),
        threads: fields[17].parse().ok()?,
    })
}

fn read_status(pid: u32) -> (u32, u64) {
    let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
        return (0, 0);
    };
    let mut uid = 0;
    let mut memory = 0;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("Uid:") {
            if let Some(real) = value.split_whitespace().next() {
                uid = real.parse().unwrap_or(0);
            }
        } else if let Some(value) = line.strip_prefix("VmRSS:")
            && let Some(kib) = value.split_whitespace().next()
        {
            memory = kib.parse::<u64>().unwrap_or(0).saturating_mul(1024);
        }
    }
    (uid, memory)
}

fn read_command(pid: u32, name: &str) -> String {
    match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(bytes) if !bytes.is_empty() => {
            let text = String::from_utf8_lossy(&bytes);
            let joined = text
                .split('\0')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if joined.trim().is_empty() {
                format!("[{name}]")
            } else {
                joined.chars().take(512).collect()
            }
        }
        _ => format!("[{name}]"),
    }
}

fn read_host_ticks() -> Option<(u64, f64)> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let mut lines = text.lines();
    let total = lines
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .try_fold(0_u64, |sum, field| {
            sum.checked_add(field.parse::<u64>().ok()?)
        })?;
    let cores = lines
        .take_while(|line| {
            line.strip_prefix("cpu").is_some_and(|suffix| {
                suffix.starts_with(|character: char| character.is_ascii_digit())
            })
        })
        .count()
        .max(1) as f64;
    Some((total, cores))
}

fn read_ticks() -> Option<TickSnapshot> {
    let (total, cores) = read_host_ticks()?;
    let mut ticks = HashMap::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|value| value.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(stat) = parse_stat(&text) {
            ticks.insert(pid, stat.ticks);
        }
    }
    Some(TickSnapshot {
        total,
        cores,
        ticks,
    })
}

fn cpu_share(previous: &TickSnapshot, current: &TickSnapshot, pid: u32, ticks: u64) -> Option<f64> {
    let previous_ticks = *previous.ticks.get(&pid)?;
    let elapsed = current.total.checked_sub(previous.total)?;
    let used = ticks.checked_sub(previous_ticks)?;
    if elapsed == 0 {
        return Some(0.0);
    }
    let percent = used as f64 / elapsed as f64 * current.cores * 100.0;
    Some(((percent * 10.0).round() / 10.0).clamp(0.0, current.cores * 100.0))
}

fn user_names() -> HashMap<u32, String> {
    let mut users = HashMap::new();
    if let Ok(text) = std::fs::read_to_string("/etc/passwd") {
        for line in text.lines() {
            let mut fields = line.split(':');
            let Some(name) = fields.next() else { continue };
            let _password = fields.next();
            let Some(uid) = fields.next().and_then(|value| value.parse::<u32>().ok()) else {
                continue;
            };
            users.insert(uid, name.to_owned());
        }
    }
    users
}

fn protected_process(pid: u32, name: &str, command: &str) -> bool {
    if pid <= 1 {
        return true;
    }
    let text = format!("{name} {command}").to_ascii_lowercase();
    [
        "rumahl-platform-service",
        "rumahl-runtime-supervisor",
        "rumahl-host-config",
        "rumahl-recovery",
        "frontend/packages/ssr/server.js",
        "rumahl-network-config",
        "rumahl-linux-auth",
        "rumahl-first-boot",
        "rumahl-hosts",
        "rumahl-grow-data",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

fn friendly_process_name(name: &str, command: &str) -> String {
    let comm = name.to_ascii_lowercase();
    let cmd = command.to_ascii_lowercase();
    if cmd.contains("rumahl-platform-service") || comm.starts_with("rumahl-platform") {
        "Platform Service".to_owned()
    } else if cmd.contains("frontend/packages/ssr/server.js") {
        "Display Service".to_owned()
    } else if cmd.contains("rumahl-runtime-supervisor") || comm.starts_with("rumahl-runtime") {
        "App Supervisor".to_owned()
    } else if cmd.contains("rumahl-host-config") || comm.starts_with("rumahl-host") {
        "Host Service".to_owned()
    } else if cmd.contains("rumahl-recovery") || comm.starts_with("rumahl-recover") {
        "Recovery Environment".to_owned()
    } else if cmd.contains("rumahl-terminal-host") || comm.starts_with("rumahl-termin") {
        "Terminal Service".to_owned()
    } else if cmd.contains("rumahl/rumahl.py") || comm.starts_with("rumahl-cli") {
        "Command Line".to_owned()
    } else if cmd.contains("com.rumahl.linux-runtime") {
        "rumahl Linux Runtime (RLR)".to_owned()
    } else if cmd.contains("rumahl-update-service") || comm.starts_with("rumahl-update") {
        "rumahl Update Service".to_owned()
    } else {
        name.to_owned()
    }
}

fn read_entries(
    previous: &TickSnapshot,
    current: &TickSnapshot,
    users: &HashMap<u32, String>,
    network_rates: Option<&HashMap<u32, f64>>,
) -> Vec<ProcessInfo> {
    let mut processes = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return processes;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|value| value.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(stat) = parse_stat(&text) else {
            continue;
        };
        let (uid, memory_bytes) = read_status(pid);
        let command = read_command(pid, &stat.name);
        let display_name = friendly_process_name(&stat.name, &command);
        let protected = protected_process(pid, &stat.name, &command);
        processes.push(ProcessInfo {
            pid,
            ppid: stat.ppid,
            display_name,
            command,
            name: stat.name,
            user: users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
            state: stat.state,
            cpu_percent: cpu_share(previous, current, pid, stat.ticks),
            memory_bytes,
            threads: stat.threads,
            network_bytes_per_sec: network_rates
                .map(|rates| rates.get(&pid).copied().unwrap_or(0.0)),
            protected,
        });
    }
    processes.sort_by(|left, right| {
        let left_cpu = left.cpu_percent.unwrap_or(-1.0);
        let right_cpu = right.cpu_percent.unwrap_or(-1.0);
        right_cpu
            .partial_cmp(&left_cpu)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| right.memory_bytes.cmp(&left.memory_bytes))
            .then_with(|| left.pid.cmp(&right.pid))
    });
    processes
}

pub fn read_processes() -> ProcessSnapshot {
    let now = Instant::now();
    let mut guard = match PREVIOUS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let prior = guard.take();
    let (previous, current) = match prior {
        Some((previous_at, previous))
            if now.duration_since(previous_at) < Duration::from_secs(30) =>
        {
            let Some(current) = read_ticks() else {
                return empty_snapshot();
            };
            (previous, current)
        }
        _ => {
            drop(guard);
            let Some(first) = read_ticks() else {
                return empty_snapshot();
            };
            std::thread::sleep(Duration::from_millis(120));
            let Some(second) = read_ticks() else {
                return empty_snapshot();
            };
            guard = match PREVIOUS.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            (first, second)
        }
    };
    let users = user_names();
    let network_rates = sample_process_network();
    let processes = read_entries(&previous, &current, &users, network_rates.as_ref());
    let count = processes.len();
    *guard = Some((Instant::now(), current));
    ProcessSnapshot {
        processes_version: 1,
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or(0),
        count,
        processes,
    }
}

fn empty_snapshot() -> ProcessSnapshot {
    ProcessSnapshot {
        processes_version: 1,
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or(0),
        count: 0,
        processes: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stat_lines_with_spaces_and_parentheses_in_comm() {
        let line = "4242 (my (test) worker) S 1 4242 4242 0 -1 4194560 100 0 0 0 12 34 0 0 20 0 7 0 12345 1000 200 0 0 0";
        let parsed = parse_stat(line).unwrap();
        assert_eq!(parsed.name, "my (test) worker");
        assert_eq!(parsed.state, "S");
        assert_eq!(parsed.ppid, 1);
        assert_eq!(parsed.ticks, 46);
        assert_eq!(parsed.threads, 7);
    }

    #[test]
    fn rejects_short_or_malformed_stat_lines() {
        assert!(parse_stat("no parentheses here").is_none());
        assert!(parse_stat("1 (x) S").is_none());
    }

    #[test]
    fn reads_the_real_process_table() {
        let snapshot = read_processes();
        assert!(snapshot.count > 0);
        let own = snapshot
            .processes
            .iter()
            .find(|process| process.pid == std::process::id())
            .expect("current process should be listed");
        assert!(own.memory_bytes > 0);
        assert!(!own.name.is_empty());
        assert!(!own.user.is_empty());
    }

    #[test]
    fn parses_ss_socket_totals_per_process() {
        let totals = parse_ss_totals(
            "ESTAB 0 0 127.0.0.1:80 127.0.0.1:5000 users:((\"nginx\",pid=42,fd=3))\n\t cubic bytes_sent:10 bytes_acked:100 bytes_received:50\nESTAB 0 0 127.0.0.1:81 127.0.0.1:5001 users:((\"node\",pid=77,fd=4))\n\t cubic bytes_acked:20 bytes_received:5\n",
        );
        assert_eq!(totals.get(&42), Some(&150));
        assert_eq!(totals.get(&77), Some(&25));
    }

    #[test]
    fn computes_cpu_share_from_tick_deltas() {
        let mut previous_ticks = HashMap::new();
        previous_ticks.insert(10, 100);
        let mut current_ticks = HashMap::new();
        current_ticks.insert(10, 200);
        let previous = TickSnapshot {
            total: 1000,
            cores: 4.0,
            ticks: previous_ticks,
        };
        let current = TickSnapshot {
            total: 1400,
            cores: 4.0,
            ticks: current_ticks,
        };
        // 100 of 400 total ticks on 4 cores = 100% of one core.
        assert_eq!(cpu_share(&previous, &current, 10, 200), Some(100.0));
        assert_eq!(cpu_share(&previous, &current, 99, 200), None);
    }
}
