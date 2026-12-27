//! Privileged A/B system-update helper entrypoint.
use std::process::ExitCode;

use rumahl_platform_buildroot::system_update::{SystemUpdateError, SystemUpdater};
use serde_json::{Value, json};

fn error_response(error: SystemUpdateError) -> Value {
    json!({ "ok": false, "error": error.code, "detail": error.detail })
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let Some(command) = arguments.next() else {
        eprintln!(
            "usage: rumahl-system-update status|apply ARTIFACT|boot-prepare|confirm|watchdog|rollback"
        );
        return ExitCode::FAILURE;
    };
    let mut updater = SystemUpdater::production();
    let response = match command.as_str() {
        "status" => updater.status(),
        "apply" => {
            let Some(artifact) = arguments.next() else {
                eprintln!("usage: rumahl-system-update apply ARTIFACT");
                return ExitCode::FAILURE;
            };
            if arguments.next().is_some() {
                eprintln!("usage: rumahl-system-update apply ARTIFACT");
                return ExitCode::FAILURE;
            }
            updater
                .apply(std::path::Path::new(&artifact))
                .unwrap_or_else(error_response)
        }
        "boot-prepare" => updater.boot_prepare().unwrap_or_else(error_response),
        "confirm" => updater.confirm().unwrap_or_else(error_response),
        "watchdog" => updater.watchdog().unwrap_or_else(error_response),
        "rollback" => updater.rollback().unwrap_or_else(error_response),
        _ => {
            eprintln!("unknown command {command}");
            return ExitCode::FAILURE;
        }
    };
    match serde_json::to_string(&response) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}
