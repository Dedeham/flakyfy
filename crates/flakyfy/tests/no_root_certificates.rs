//! Flakyfy on a system with no root certificates (a native install without `ca-certificates`)
//! stops at start with one plain line that names the fix, and no panic.
//!
//! The root certificates come from `SSL_CERT_FILE` and `SSL_CERT_DIR` when they are set, so an
//! empty file and an empty folder stand for a system without any. Linux only: elsewhere the
//! system's own certificate store answers, whatever those two say.
#![cfg(target_os = "linux")]

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn without_root_certificates_flakyfy_stops_with_one_line_naming_ca_certificates() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let no_certificates = dir.path().join("none.pem");
    std::fs::write(&no_certificates, "").unwrap();
    let no_folder = dir.path().join("certs");
    std::fs::create_dir(&no_folder).unwrap();

    let mut flakyfy = Command::new(env!("CARGO_BIN_EXE_flakyfy"))
        .env("SSL_CERT_FILE", &no_certificates)
        .env("SSL_CERT_DIR", &no_folder)
        .env("FLAKYFY_SETTINGS_PATH", dir.path().join("settings.json"))
        .env("ASPNETCORE_URLS", "http://127.0.0.1:0")
        .env("RUST_BACKTRACE", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("flakyfy starts");

    // It stops by itself at once; a start that went on to serve is killed and fails the test.
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = flakyfy.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > deadline {
            flakyfy.kill().ok();
            flakyfy.wait().ok();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    flakyfy
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    flakyfy
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    let status =
        status.unwrap_or_else(|| panic!("flakyfy kept running; stdout:\n{stdout}\nstderr:\n{stderr}"));

    assert_eq!(
        status.code(),
        Some(flakyfy::host::SYSTEM_SETUP_EXIT),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines: Vec<&str> = stdout.lines().chain(stderr.lines()).collect();
    assert_eq!(lines.len(), 1, "one line, nothing else: {lines:#?}");
    let line = lines[0];
    assert!(line.contains("Flakyfy can't start"), "{line}");
    assert!(
        line.contains("No CA certificates were loaded from the system"),
        "{line}"
    );
    assert!(line.contains("apt install ca-certificates"), "{line}");
    assert!(!line.contains("panicked"), "{line}");
}
