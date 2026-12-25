//! A small helper the sandbox tests confine. It also handles the sandbox launcher flags first, so
//! it can stand in for the application binary as both launcher and confined program.

use std::ffi::OsString;
use std::io::Write as _;
use std::process::{Command, ExitCode};
use std::time::Duration;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = gridcraft_sandbox::handle_args(&args) {
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    let code = run(&args);
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn run(args: &[OsString]) -> i32 {
    let Some(mode) = args.first().and_then(|a| a.to_str()) else {
        eprintln!("sandbox-helper: missing mode");
        return 2;
    };
    let arg = |index: usize| args.get(index).map(|a| a.to_string_lossy().into_owned());
    match mode {
        "exit" => arg(1).and_then(|s| s.parse().ok()).unwrap_or(0),
        "read" => {
            let Some(path) = arg(1) else { return 2 };
            match std::fs::read(&path) {
                Ok(bytes) => match std::io::stdout().write_all(&bytes) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("write stdout failed: {e}");
                        1
                    }
                },
                Err(e) => {
                    eprintln!("read failed: {e}");
                    1
                }
            }
        }
        "write" => {
            let Some(path) = arg(1) else { return 2 };
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut f| f.write_all(b"x")) {
                Ok(()) => {
                    println!("wrote");
                    0
                }
                Err(e) => {
                    eprintln!("write failed: {e}");
                    1
                }
            }
        }
        "connect" => {
            let Some(addr) = arg(1).and_then(|s| s.parse().ok()) else { return 2 };
            match std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
                Ok(_) => {
                    println!("connected");
                    0
                }
                Err(e) => {
                    eprintln!("connect failed: {e}");
                    1
                }
            }
        }
        "spawn" => {
            let Ok(exe) = std::env::current_exe() else { return 1 };
            match Command::new(exe).arg("exit").arg("0").status() {
                Ok(status) => {
                    println!("spawned {}", status.code().unwrap_or(-1));
                    0
                }
                Err(e) => {
                    eprintln!("spawn failed: {e}");
                    1
                }
            }
        }
        "alloc" => {
            let Some(bytes) = arg(1).and_then(|s| s.parse::<usize>().ok()) else { return 2 };
            let mut buf: Vec<u8> = Vec::new();
            if let Err(e) = buf.try_reserve_exact(bytes) {
                eprintln!("alloc failed: {e}");
                return 1;
            }
            buf.resize(bytes, 1);
            println!("allocated {}", buf.len());
            0
        }
        "sleep" => {
            let Some(ms) = arg(1).and_then(|s| s.parse::<u64>().ok()) else { return 2 };
            std::thread::sleep(Duration::from_millis(ms));
            0
        }
        "env" => {
            for (key, value) in std::env::vars_os() {
                println!("{}={}", key.to_string_lossy(), value.to_string_lossy());
            }
            0
        }
        _ => {
            eprintln!("sandbox-helper: unknown mode {mode}");
            2
        }
    }
}
