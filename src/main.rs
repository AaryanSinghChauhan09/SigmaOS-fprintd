#![forbid(unsafe_code)]
//! sigmaos-fprintd — fingerprint service CLI (fprintd-style).
//!
//! Commands:
//!   start | stop | status
//!   device add <id> <name> [--type optical|capacitive|ultrasonic] [--max N]
//!   device list | device remove <id>
//!   device claim <id> <user> | device release <id> <user>
//!   enroll <user> <device> <finger>
//!   fingerprints <user> | delete <template-id>
//!   auth start <user> <device> [--identify]
//!   auth complete <session> success|failure|cancel|timeout|error
//!   auth result <session> | auth list | auth cancel <session>
//!   stats
//!
//! State: `--file PATH`, `$SIGMAOS_FPRINTD_FILE`, else
//! `$XDG_STATE_HOME/sigmaos/fprintd.json`.

use fprintd::{AuthResult, FingerprintDevice, FingerprintService, SensorType};
use std::path::PathBuf;
use std::process::ExitCode;

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-fprintd: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-fprintd [--file PATH] <command>\n\
         \n\
         commands:\n\
         \x20 start | stop | status\n\
         \x20 device add <id> <name> [--type T] [--max N]\n\
         \x20 device list | device remove <id>\n\
         \x20 device claim <id> <user> | device release <id> <user>\n\
         \x20 enroll <user> <device> <finger>\n\
         \x20 fingerprints <user> | delete <template-id>\n\
         \x20 auth start <user> <device> [--identify]\n\
         \x20 auth complete <session> <result>\n\
         \x20 auth result <session> | auth list | auth cancel <session>\n\
         \x20 stats";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn state_path(args: &[String]) -> Result<(PathBuf, Vec<String>), ExitCode> {
    let mut path = std::env::var("SIGMAOS_FPRINTD_FILE")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            std::env::var("XDG_STATE_HOME")
                .ok()
                .map(|d| PathBuf::from(d).join("sigmaos/fprintd.json"))
        })
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".local/state/sigmaos/fprintd.json"))
        })
        .unwrap_or_else(|| PathBuf::from("fprintd.json"));
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--file" {
            match it.next() {
                Some(p) => path = PathBuf::from(p),
                None => return Err(fail("--file requires a path")),
            }
        } else {
            rest.push(a.clone());
        }
    }
    Ok((path, rest))
}

fn arg_at(args: &[String], i: usize) -> &str {
    args.get(i).map(String::as_str).unwrap_or("")
}

fn parse_result(s: &str) -> Result<AuthResult, ExitCode> {
    match s {
        "success" => Ok(AuthResult::Success),
        "failure" => Ok(AuthResult::Failure),
        "cancel" | "cancelled" => Ok(AuthResult::Cancelled),
        "timeout" => Ok(AuthResult::Timeout),
        "error" => Ok(AuthResult::Error),
        _ => Err(fail(format!("bad auth result {s:?}"))),
    }
}

fn result_name(r: AuthResult) -> &'static str {
    match r {
        AuthResult::Success => "success",
        AuthResult::Failure => "failure",
        AuthResult::Cancelled => "cancelled",
        AuthResult::Timeout => "timeout",
        AuthResult::Error => "error",
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        help();
    }
    let (path, rest) = match state_path(&args) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let svc = match FingerprintService::load_from(&path) {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    let (cmd, rest) = match rest.split_first() {
        Some((c, sub)) => (c.as_str(), sub),
        None => usage(),
    };

    let mut dirty = false;
    match cmd {
        "start" => {
            svc.start();
            dirty = true;
        }
        "stop" => {
            svc.stop();
            dirty = true;
        }
        "status" => println!("running: {}", svc.is_running()),
        "device" => match rest.first().map(String::as_str) {
            Some("add") => {
                if arg_at(rest, 1).is_empty() || arg_at(rest, 2).is_empty() {
                    usage();
                }
                let mut dev = FingerprintDevice::new(arg_at(rest, 1), arg_at(rest, 2));
                let mut i = 3;
                while i < rest.len() {
                    match rest[i].as_str() {
                        "--type" => {
                            dev.sensor_type = match arg_at(rest, i + 1) {
                                "optical" => SensorType::Optical,
                                "ultrasonic" => SensorType::Ultrasonic,
                                _ => SensorType::Capacitive,
                            };
                            i += 2;
                        }
                        "--max" => {
                            dev.max_fingerprints = arg_at(rest, i + 1).parse().unwrap_or(10);
                            i += 2;
                        }
                        other => return fail(format!("unknown device add arg {other:?}")),
                    }
                }
                svc.add_device(dev);
                dirty = true;
            }
            Some("list") => {
                for d in svc.list_devices() {
                    println!(
                        "{}\t{}\t{:?}\t{:?}\tstored={}/{}\tclaimed={}",
                        d.id,
                        d.name,
                        d.sensor_type,
                        d.state,
                        d.stored_fingerprints,
                        d.max_fingerprints,
                        d.claimed_by.as_deref().unwrap_or("-")
                    );
                }
            }
            Some("remove") => {
                svc.remove_device(arg_at(rest, 1));
                dirty = true;
            }
            Some("claim") => {
                if let Err(e) = svc.claim_device(arg_at(rest, 1), arg_at(rest, 2)) {
                    return fail(e);
                }
                dirty = true;
            }
            Some("release") => {
                if let Err(e) = svc.release_device(arg_at(rest, 1), arg_at(rest, 2)) {
                    return fail(e);
                }
                dirty = true;
            }
            _ => usage(),
        },
        "enroll" => {
            match svc.enroll(arg_at(rest, 0), arg_at(rest, 1), arg_at(rest, 2)) {
                Ok(t) => println!("enrolled {} -> {}", t.finger, t.id),
                Err(e) => return fail(e),
            }
            dirty = true;
        }
        "fingerprints" => {
            for t in svc.list_fingerprints(arg_at(rest, 0)) {
                println!(
                    "{}\t{}\t{}\t{}\tdevice={}",
                    t.id, t.username, t.finger, t.enrolled_ms, t.device_id
                );
            }
        }
        "delete" => {
            if let Err(e) = svc.delete_template(arg_at(rest, 0)) {
                return fail(e);
            }
            dirty = true;
        }
        "auth" => match rest.first().map(String::as_str) {
            Some("start") => {
                let is_identify = rest.iter().any(|a| a == "--identify");
                match svc.start_auth(arg_at(rest, 1), arg_at(rest, 2), is_identify) {
                    Ok(s) => println!("{}", s.id),
                    Err(e) => return fail(e),
                }
                dirty = true;
            }
            Some("complete") => {
                let result = match parse_result(arg_at(rest, 2)) {
                    Ok(r) => r,
                    Err(c) => return c,
                };
                if let Err(e) = svc.complete_auth(arg_at(rest, 1), result) {
                    return fail(e);
                }
                dirty = true;
            }
            Some("result") => match svc.get_auth_result(arg_at(rest, 1)) {
                Some(r) => println!("{}", result_name(r)),
                None => println!("pending"),
            },
            Some("list") => {
                for s in svc.list_sessions() {
                    println!(
                        "{}\t{}\t{}\tresult={}",
                        s.id,
                        s.username,
                        s.device_id,
                        s.result.map(result_name).unwrap_or("pending")
                    );
                }
            }
            Some("cancel") => {
                if let Err(e) = svc.cancel_auth(arg_at(rest, 1)) {
                    return fail(e);
                }
                dirty = true;
            }
            _ => usage(),
        },
        "stats" => {
            println!("running: {}", svc.is_running());
            println!("devices: {}", svc.list_devices().len());
            println!("sessions: {}", svc.list_sessions().len());
            for d in svc.list_devices() {
                println!(
                    "  {}: {} stored, state {:?}, claimed {}",
                    d.id,
                    d.stored_fingerprints,
                    d.state,
                    d.claimed_by.as_deref().unwrap_or("-")
                );
            }
        }
        _ => usage(),
    }

    if dirty {
        if let Err(e) = svc.save_to(&path) {
            return fail(format!("cannot save {}: {e}", path.display()));
        }
    }
    ExitCode::SUCCESS
}
