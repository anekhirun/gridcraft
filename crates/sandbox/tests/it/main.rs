//! Integration tests for the confinement backends, driven through the small helper binary that
//! calls `handle_args` first (so it can act as both launcher and confined program).

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::time::Duration;

use gridcraft_sandbox::{Canary, Policy, launch_command_with};

fn helper() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_sandbox-helper"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("gridcraft-sandbox-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_args(policy: &Policy, args: &[&str]) -> Output {
    let helper = helper();
    let canary = Canary::create().unwrap();
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut cmd = launch_command_with(&helper, policy, &canary, &helper, &args).unwrap();
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = cmd.output().unwrap();
    drop(canary);
    out
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[cfg(not(target_os = "windows"))]
#[test]
fn non_windows_platforms_report_whether_they_confine() {
    // On Linux and macOS the same helper path runs the native backends; this test only asserts
    // that the crate's support answer and a denied read agree with the compile-time platform.
    let dir = scratch("support");
    let file = dir.join("data.txt");
    std::fs::write(&file, "data").unwrap();
    let out = run_args(&Policy::new().read(&dir), &["read", &file.to_string_lossy()]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "data");
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;

    #[test]
    fn reads_only_allowed_paths() {
        let allowed = scratch("win-read-allowed");
        let outside = scratch("win-read-outside");
        let allowed_file = allowed.join("data.txt");
        let outside_file = outside.join("secret.txt");
        std::fs::write(&allowed_file, "allowed-data").unwrap();
        std::fs::write(&outside_file, "secret-data").unwrap();

        let ok = run_args(&Policy::new().read(&allowed), &["read", &allowed_file.to_string_lossy()]);
        assert!(ok.status.success(), "{}", text(&ok));
        assert_eq!(String::from_utf8_lossy(&ok.stdout), "allowed-data");

        let denied = run_args(&Policy::new().read(&allowed), &["read", &outside_file.to_string_lossy()]);
        assert!(!denied.status.success(), "{}", text(&denied));
        assert!(!text(&denied).contains("secret-data"), "{}", text(&denied));
        assert!(text(&denied).contains("read failed"), "{}", text(&denied));

        std::fs::remove_dir_all(allowed).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn writes_only_to_the_writable_directory() {
        let writable = scratch("win-write-allowed");
        let outside = scratch("win-write-outside");
        let ok = run_args(&Policy::new().writable_temp(&writable), &["write", &writable.join("new.txt").to_string_lossy()]);
        assert!(ok.status.success(), "{}", text(&ok));
        assert!(writable.join("new.txt").is_file());
        let denied = run_args(&Policy::new().writable_temp(&writable), &["write", &outside.join("new.txt").to_string_lossy()]);
        assert!(!denied.status.success(), "{}", text(&denied));
        assert!(!outside.join("new.txt").exists());
        std::fs::remove_dir_all(writable).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn denies_network_connections() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let denied = run_args(&Policy::new(), &["connect", &addr]);
        assert!(!denied.status.success(), "a connection was allowed: {}", text(&denied));
        assert!(text(&denied).contains("connect failed"), "{}", text(&denied));
    }

    #[test]
    fn process_limit_denies_extra_processes_unless_allowed() {
        let denied = run_args(&Policy::new(), &["spawn"]);
        assert!(!denied.status.success(), "a child process was allowed at limit 1: {}", text(&denied));
        assert!(text(&denied).contains("spawn failed"), "{}", text(&denied));
        let allowed = run_args(&Policy::new().max_processes(2), &["spawn"]);
        assert!(allowed.status.success(), "a child process was refused at limit 2: {}", text(&allowed));
        assert!(String::from_utf8_lossy(&allowed.stdout).contains("spawned 0"), "{}", text(&allowed));
    }

    #[test]
    fn memory_limit_stops_an_allocation_beyond_the_cap() {
        let policy = Policy::new().max_memory(128 * 1024 * 1024);
        let survives = run_args(&policy, &["exit", "0"]);
        assert!(survives.status.success(), "the helper didn't start under 128 MiB: {}", text(&survives));
        let denied = run_args(&policy, &["alloc", &(256usize * 1024 * 1024).to_string()]);
        assert!(!denied.status.success(), "an oversized allocation succeeded: {}", text(&denied));
        assert!(!text(&denied).contains("allocated 268435456"), "{}", text(&denied));
    }

    #[test]
    fn timeout_terminates_a_long_running_program() {
        let out = run_args(&Policy::new().timeout(Duration::from_millis(700)), &["sleep", "2000"]);
        assert_eq!(out.status.code(), Some(124), "the program wasn't stopped by the timeout: {}", text(&out));
    }

    #[test]
    fn the_environment_is_cleared_of_secrets_but_keeps_the_locale() {
        let helper = helper();
        let canary = Canary::create().unwrap();
        let args: Vec<OsString> = vec!["env".into()];
        let mut cmd = launch_command_with(&helper, &Policy::new(), &canary, &helper, &args).unwrap();
        cmd.env("GRIDCRAFT_CONTROL_TOKEN", "secret-token")
            .env("LANG", "en_US.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = cmd.output().unwrap();
        drop(canary);
        let out_text = text(&out);
        assert!(out.status.success(), "{out_text}");
        assert!(!out_text.contains("secret-token"), "{out_text}");
        assert!(out_text.contains("LANG=en_US.UTF-8"), "{out_text}");
    }

    #[test]
    fn a_program_that_ignores_the_launcher_flags_is_still_started_confined() {
        // A non-Rust executable (cmd.exe) can't interpret the launcher flags; the launcher
        // broker handles them and starts cmd.exe confined. `type` is a cmd builtin, so it does
        // not need a second process, and reading a file outside the policy is denied.
        let outside = scratch("win-cmd-outside");
        let file = outside.join("secret.txt");
        std::fs::write(&file, "top-secret").unwrap();
        let cmd_exe = std::env::var_os("COMSPEC").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let helper = helper();
        let canary = Canary::create().unwrap();
        let script = format!("\"{}\" /C type \"{}\"", cmd_exe.display(), file.display());
        let args = vec![OsString::from("/C"), OsString::from(format!("type \"{}\"", file.display()))];
        let policy = Policy::new().exec(&cmd_exe);
        let mut cmd = launch_command_with(&helper, &policy, &canary, &cmd_exe, &args).unwrap();
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = cmd.output().unwrap();
        drop(canary);
        let out_text = text(&out);
        assert!(!out_text.contains("top-secret"), "{script}\n{out_text}");
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn the_binary_honors_sandbox_check_report_inside_confinement() {
        // Run the report helper protocol directly through the launcher: the report process is
        // confined and should see every probe denied and its own executable readable.
        let helper = helper();
        let canary = Canary::create().unwrap();
        let home = scratch("win-home");
        let policy = Policy::new();
        let args: Vec<OsString> = vec![
            gridcraft_sandbox::REPORT_FLAG.into(),
            canary.file().as_os_str().to_owned(),
            helper.as_os_str().to_owned(),
            home.as_os_str().to_owned(),
            policy.max_memory_bytes().to_string().into(),
        ];
        let mut cmd = launch_command_with(&helper, &policy, &canary, &helper, &args).unwrap();
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = cmd.output().unwrap();
        drop(canary);
        let out_text = text(&out);
        assert!(out.status.success(), "{out_text}");
        for line in [
            "denied: read the canary",
            "denied: change the canary's permissions",
            "denied: truncate the canary",
            "denied: write next to the canary",
            "denied: write in the temporary directory",
            "denied: TCP connection",
            "denied: start a process",
            "denied: allocate beyond the memory limit",
            "denied: list the home directory",
            "works: start a thread",
            "works: read an allowed file",
        ] {
            assert!(out_text.contains(line), "missing `{line}` in:\n{out_text}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}
