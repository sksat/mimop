//! BMP remote server E2E tests.
//!
//! Tests that probe-rs can connect to essiun's BMP server and
//! enumerate the emulated ARM debug port and access ports.
//!
//! # Serialization scope (WF-H)
//!
//! [`serialize`] runs these tests one at a time **across processes**, not
//! just within this test binary. Each test gives its `probe-rs` client a
//! hard wall-clock budget (`timeout ...`), and two `cargo test` runs of
//! this binary side by side (a developer's shell next to a CI job, two
//! CI jobs on one runner, or two git worktrees of this repo being tested
//! at once) contend for CPU enough to blow that budget.
//!
//! It takes two locks, in this order:
//!
//! 1. [`TEST_MUTEX`], an in-process `Mutex`, which orders the test
//!    threads of this binary among themselves.
//! 2. An OS file lock ([`std::fs::File::lock`], stable since Rust 1.89)
//!    on [`bmp_e2e_lock_path`], which orders this process against every
//!    other one.
//!
//! The mutex comes first because a file lock's behaviour between two
//! handles *in the same process* is platform-dependent (per open file
//! description on Linux `flock`, but not guaranteed elsewhere); with the
//! mutex held, only one thread per process ever reaches the file lock, so
//! the file lock is only ever contended between processes, where its
//! semantics are uniform.
//!
//! The lock file lives in the system temp dir rather than under `target/`
//! so that checkouts with separate target dirs (git worktrees) are also
//! serialized — they share the CPU as much as two runs in one checkout
//! do. No stale-lock handling is needed: the OS drops the lock when the
//! holding process exits, however it exits. The file itself is left
//! behind (empty) on purpose; deleting it would race with a process that
//! has just opened it.
//!
//! If the lock file cannot be opened or locked, the test proceeds with
//! only the in-process mutex and says so on stderr: a missing lock costs
//! at most the flake it prevents, not a spurious failure.
//!
//! Listen ports are asked of the OS per attempt and the server is retried
//! on early exit ([`start_bmp_server_with_firmware`]), so a port collision
//! with an unrelated process self-heals independently of this lock.

use std::fs::{File, OpenOptions};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Serializes the BMP E2E tests within this test binary (the first of the
/// two locks taken by [`serialize`]; see the module doc).
static TEST_MUTEX: Mutex<()> = Mutex::new(());

/// Path of the cross-process lock file taken by [`serialize`].
fn bmp_e2e_lock_path() -> PathBuf {
    std::env::temp_dir().join("essiun-bmp_e2e.lock")
}

/// Held for the duration of one BMP E2E test; see [`serialize`].
///
/// Fields drop in declaration order, so the file lock is released before
/// the mutex — the reverse of acquisition.
struct SerialGuard {
    _file_lock: Option<File>,
    _mutex: MutexGuard<'static, ()>,
}

/// Take the in-process mutex, then the cross-process file lock (see the
/// module doc for why in that order).
///
/// Mutex poisoning is ignored so that one failing test does not cascade
/// into spurious failures in the others.
fn serialize() -> SerialGuard {
    let mutex = TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    SerialGuard {
        _file_lock: lock_across_processes(),
        _mutex: mutex,
    }
}

/// Open [`bmp_e2e_lock_path`] and block until it is exclusively locked.
///
/// Returns `None` (after a note on stderr) if that is not possible, so the
/// caller degrades to in-process serialization rather than failing.
fn lock_across_processes() -> Option<File> {
    let path = bmp_e2e_lock_path();
    // Read-only fallback: the file may already exist, created by another
    // user on a shared machine, and an exclusive lock does not need write
    // access.
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .or_else(|_| File::open(&path));
    let file = match file {
        Ok(f) => f,
        Err(e) => {
            eprintln!(
                "warning: cannot open {}: {e}; BMP E2E tests are serialized in-process only",
                path.display()
            );
            return None;
        }
    };
    if let Err(e) = file.lock() {
        eprintln!(
            "warning: cannot lock {}: {e}; BMP E2E tests are serialized in-process only",
            path.display()
        );
        return None;
    }
    Some(file)
}

/// `cargo` arguments that build `essiun` into `target/<profile_dir>/`,
/// where `profile_dir` is the directory this test binary was built into.
///
/// Cargo names each profile's output directory after the profile, except
/// that `dev` (and `test`, which inherits from it) write to `debug/`. So
/// the directory name maps back to a profile name for every profile,
/// custom ones (`--profile ci` → `target/ci/`) included. Returns `None`
/// for a non-UTF-8 directory name, which no cargo profile can produce.
fn essiun_build_args(profile_dir: &std::ffi::OsStr) -> Option<Vec<String>> {
    let profile = match profile_dir.to_str()? {
        "debug" => "dev",
        other => other,
    };
    Some(
        ["build", "-p", "essiun-cli", "--profile", profile]
            .map(String::from)
            .to_vec(),
    )
}

/// Ask the OS for a free TCP port on loopback.
///
/// The listener is dropped immediately, so there is a small race window before
/// the BMP server binds the port. Callers retry on early server exit (see
/// [`start_bmp_server_with_firmware`]), which covers both that race and a
/// collision with a concurrently running `cargo test` process.
fn alloc_free_port() -> Option<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    drop(listener);
    Some(port)
}

/// Check if probe-rs 0.31+ is available.
fn probe_rs_available() -> bool {
    Command::new("probe-rs")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Start BMP server with the rtt_hello firmware.
///
/// Returns the child process and the port it is listening on.
fn start_bmp_server() -> Option<(std::process::Child, u16)> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    start_bmp_server_with_firmware(&manifest_dir.join("tests/firmware-rtt"), "rtt_hello")
}

/// Start BMP server with the defmt_hello firmware.
///
/// Returns the child process and the port it is listening on.
fn start_bmp_server_defmt() -> Option<(std::process::Child, u16)> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    start_bmp_server_with_firmware(&manifest_dir.join("tests/firmware-defmt"), "defmt_hello")
}

/// Number of port-allocation attempts before giving up on starting the server.
const PORT_RETRIES: usize = 5;

/// Start BMP server in background with the given firmware.
///
/// The listen port is obtained from the OS (see [`alloc_free_port`]); if the
/// server exits early (e.g. because the port was taken between the probe and
/// the bind) a fresh port is tried.
fn start_bmp_server_with_firmware(
    fw_dir: &std::path::Path,
    bin_name: &str,
) -> Option<(std::process::Child, u16)> {
    let elf_path = fw_dir.join(format!("target/thumbv6m-none-eabi/release/{}", bin_name));

    // Build firmware if needed
    Command::new("cargo")
        .args(["build", "--release", "--bin", bin_name])
        .current_dir(fw_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;

    if !elf_path.exists() {
        return None;
    }

    // Find essiun binary — it's in target/<profile>/ (sibling of
    // target/<profile>/deps/, where this test binary lives).
    let test_exe = std::env::current_exe().ok()?;
    let target_dir = test_exe.parent()?.parent()?; // target/debug/ or target/release/
    let essiun = target_dir.join("essiun");
    if !essiun.exists() {
        // WF-G/WF-H: build into the same profile directory we are about to
        // look in. A bare `cargo build -p essiun-cli` always writes
        // target/debug/essiun, so under `cargo test --release` or a custom
        // `--profile` the fallback built a binary the check below could
        // never find, and the tests silently skipped instead of running.
        let args = essiun_build_args(target_dir.file_name()?)?;
        // Pin the working directory to the workspace root rather than this
        // crate's manifest dir: `cargo` would otherwise walk up from
        // soc/rp2040 to find the workspace, which works today only because
        // this crate happens to be a member. Naming the root directly removes
        // that dependency (the test harness' own cwd is not guaranteed to be
        // inside the workspace at all).
        Command::new("cargo")
            .args(&args)
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        if !essiun.exists() {
            return None;
        }
    }

    eprintln!("essiun binary: {:?}", essiun);
    eprintln!("firmware: {:?}", elf_path);

    for attempt in 1..=PORT_RETRIES {
        let port = alloc_free_port()?;
        // WF-G: discard the server's output instead of piping it. Nothing
        // drains these pipes while the server runs — it outlives this
        // function and is only killed at the end of the test — so a chatty
        // build would fill the ~64 KiB pipe buffer and wedge the server
        // mid-session, with the failure showing up as an unexplained
        // probe-rs timeout. A reader thread per stream would fix that, but
        // it is a lot of machinery for output no assertion looks at; to see
        // it, run the same `essiun run --bmp <port>` command by hand.
        let mut child = Command::new(&essiun)
            .args(["run", elf_path.to_str()?, "--bmp", &port.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        // Wait for server to be ready. We can't TcpStream::connect because the server
        // only accepts one connection (probe-rs will be the client). Instead, just wait
        // a fixed time for the server to start listening.
        std::thread::sleep(Duration::from_secs(2));

        // Verify server is still running
        match child.try_wait().ok().flatten() {
            None => return Some((child, port)),
            Some(status) => {
                // WF-G: the server's stderr is no longer captured (see the
                // spawn above), so the exit status is all we can report here.
                eprintln!(
                    "BMP server on port {} exited early with status: {:?} (attempt {}/{}); \
                     rerun `essiun run <elf> --bmp <port>` by hand to see its output",
                    port, status, attempt, PORT_RETRIES
                );
            }
        }
    }
    None
}

/// WF-H: the fallback `essiun` build targets the profile this test binary
/// was built with, so the binary lands in the directory we look in.
#[test]
fn essiun_build_args_follow_the_test_profile_dir() {
    let args = |dir: &str| essiun_build_args(std::ffi::OsStr::new(dir));
    let expected = |profile: &str| {
        Some(
            ["build", "-p", "essiun-cli", "--profile", profile]
                .map(String::from)
                .to_vec(),
        )
    };
    // target/debug/ is the `dev` profile's output directory (and the
    // `test` profile's, which inherits from it).
    assert_eq!(args("debug"), expected("dev"));
    assert_eq!(args("release"), expected("release"));
    // A custom profile's directory is named after the profile itself;
    // this is the case the old debug/release switch got wrong.
    assert_eq!(args("ci"), expected("ci"));
}

/// WF-H: [`serialize`] also holds an OS file lock, so a second handle —
/// standing in for another `cargo test` process — cannot take it.
///
/// Linux-only: `std::fs::File::lock` is `flock(2)` there, whose locks
/// belong to the open file description, so two handles in one process
/// exclude each other exactly as two processes would. Other platforms'
/// same-process semantics differ and are not what this test is about.
#[cfg(target_os = "linux")]
#[test]
fn serialize_holds_a_cross_process_file_lock() {
    let _guard = serialize();
    let other = std::fs::File::open(bmp_e2e_lock_path())
        .expect("serialize() should have created the lock file");
    match other.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => {}
        Ok(()) => panic!("lock file was not held while serialize() guard is alive"),
        Err(std::fs::TryLockError::Error(e)) => panic!("try_lock failed: {e}"),
    }
}

/// probe-rs info connects and sees the DP + AP.
#[test]
fn probe_rs_info_discovers_dp_and_ap() {
    let _guard = serialize();
    if !probe_rs_available() {
        eprintln!("skipping: probe-rs not available");
        return;
    }

    let (mut server, port) = match start_bmp_server() {
        Some((s, port)) => {
            eprintln!("BMP server started (pid {}) on port {}", s.id(), port);
            (s, port)
        }
        None => {
            eprintln!("skipping: could not start BMP server (firmware build unavailable?)");
            return;
        }
    };

    let probe_arg = format!("1d50:6018:127.0.0.1:{}", port);
    eprintln!(
        "Running: probe-rs info --probe {} --protocol swd",
        probe_arg
    );
    // Use timeout to prevent hanging on AP enumeration (256 APs).
    // `-k 5` escalates to SIGKILL 5s after SIGTERM: probe-rs blocked on the BMP
    // socket ignores SIGTERM and would otherwise park forever.
    let output = Command::new("timeout")
        .args([
            "-k",
            "5",
            "10",
            "probe-rs",
            "info",
            "--probe",
            &probe_arg,
            "--protocol",
            "swd",
        ])
        .output()
        .expect("failed to run probe-rs info");

    let _ = server.kill();
    let _ = server.wait();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr);

    eprintln!("probe-rs info output:\n{}", combined);

    assert!(
        combined.contains("DPv1"),
        "expected DPv1 in output: {}",
        combined
    );
    assert!(
        combined.contains("MemoryAP"),
        "expected MemoryAP in output: {}",
        combined
    );
    assert!(
        combined.contains("AmbaAhb3"),
        "expected AmbaAhb3 in output: {}",
        combined
    );
}

/// probe-rs run downloads and executes firmware via BMP remote.
#[test]
fn probe_rs_run_downloads_and_executes() {
    let _guard = serialize();
    if !probe_rs_available() {
        eprintln!("skipping: probe-rs not available");
        return;
    }

    let (mut server, port) = match start_bmp_server() {
        Some(s) => {
            eprintln!("BMP server started on port {} for run test", s.1);
            s
        }
        None => {
            eprintln!("skipping: could not start BMP server");
            return;
        }
    };

    // Find chip description file
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let chip_yaml = manifest_dir.join("essiun-bmp-chip.yaml");
    if !chip_yaml.exists() {
        eprintln!("skipping: essiun-bmp-chip.yaml not found");
        let _ = server.kill();
        let _ = server.wait();
        return;
    }

    let probe_arg = format!("1d50:6018:127.0.0.1:{}", port);
    let output = Command::new("timeout")
        .args([
            // `-k 5`: SIGKILL 5s after SIGTERM (probe-rs blocked on the BMP
            // socket ignores SIGTERM and would otherwise park forever).
            "-k",
            "5",
            "15",
            "probe-rs",
            "run",
            "--probe",
            &probe_arg,
            "--chip-description-path",
            chip_yaml.to_str().unwrap(),
            "--chip",
            "essiun-rp2040",
            "--protocol",
            "swd",
            "--no-location",
            manifest_dir
                .join("tests/firmware-rtt/target/thumbv6m-none-eabi/release/rtt_hello")
                .to_str()
                .unwrap(),
        ])
        .output()
        .expect("failed to run probe-rs run");

    let _ = server.kill();
    let _ = server.wait();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr);
    eprintln!("probe-rs run output:\n{}", combined);

    // probe-rs run should reach the "Finished" stage (flash complete)
    assert!(
        combined.contains("Finished"),
        "expected 'Finished' (flash complete) in output: {}",
        combined
    );

    // Firmware should produce RTT output (rtt_hello prints "Hello RTT!")
    assert!(
        combined.contains("Hello RTT!"),
        "expected 'Hello RTT!' from firmware RTT output: {}",
        combined
    );

    // Should NOT report "Firmware exited unexpectedly"
    assert!(
        !combined.contains("Firmware exited unexpectedly"),
        "unexpected firmware exit reported: {}",
        combined
    );
}

/// probe-rs run with defmt firmware produces decoded defmt output.
#[test]
fn probe_rs_run_defmt_output() {
    let _guard = serialize();
    if !probe_rs_available() {
        eprintln!("skipping: probe-rs not available");
        return;
    }

    let (mut server, port) = match start_bmp_server_defmt() {
        Some(s) => {
            eprintln!("BMP server started on port {} for defmt test", s.1);
            s
        }
        None => {
            eprintln!("skipping: could not start BMP server (defmt firmware build unavailable?)");
            return;
        }
    };

    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let chip_yaml = manifest_dir.join("essiun-bmp-chip.yaml");
    if !chip_yaml.exists() {
        eprintln!("skipping: essiun-bmp-chip.yaml not found");
        let _ = server.kill();
        let _ = server.wait();
        return;
    }

    let probe_arg = format!("1d50:6018:127.0.0.1:{}", port);
    let output = Command::new("timeout")
        .args([
            // `-k 5`: SIGKILL 5s after SIGTERM (probe-rs blocked on the BMP
            // socket ignores SIGTERM and would otherwise park forever).
            "-k",
            "5",
            "15",
            "probe-rs",
            "run",
            "--probe",
            &probe_arg,
            "--chip-description-path",
            chip_yaml.to_str().unwrap(),
            "--chip",
            "essiun-rp2040",
            "--protocol",
            "swd",
            "--no-location",
            manifest_dir
                .join("tests/firmware-defmt/target/thumbv6m-none-eabi/release/defmt_hello")
                .to_str()
                .unwrap(),
        ])
        .output()
        .expect("failed to run probe-rs run");

    let _ = server.kill();
    let _ = server.wait();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr);
    eprintln!("probe-rs run defmt output:\n{}", combined);

    assert!(
        combined.contains("Finished"),
        "expected 'Finished' in output: {}",
        combined
    );

    // defmt firmware prints "Hello defmt!" at INFO level
    assert!(
        combined.contains("Hello defmt!"),
        "expected 'Hello defmt!' from defmt firmware: {}",
        combined
    );

    assert!(
        !combined.contains("Firmware exited unexpectedly"),
        "unexpected firmware exit reported: {}",
        combined
    );
}

/// probe-rs attach connects to a running target without flashing,
/// and reads RTT output via BMP remote.
#[test]
fn probe_rs_attach_reads_rtt() {
    let _guard = serialize();
    if !probe_rs_available() {
        eprintln!("skipping: probe-rs not available");
        return;
    }

    let (mut server, port) = match start_bmp_server() {
        Some(s) => {
            eprintln!("BMP server started on port {} for attach test", s.1);
            s
        }
        None => {
            eprintln!("skipping: could not start BMP server");
            return;
        }
    };

    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let chip_yaml = manifest_dir.join("essiun-bmp-chip.yaml");
    if !chip_yaml.exists() {
        eprintln!("skipping: essiun-bmp-chip.yaml not found");
        let _ = server.kill();
        let _ = server.wait();
        return;
    }

    let fw_elf =
        manifest_dir.join("tests/firmware-rtt/target/thumbv6m-none-eabi/release/rtt_hello");

    let probe_arg = format!("1d50:6018:127.0.0.1:{}", port);
    // attach does NOT flash — it connects to the already-running firmware
    // and reads RTT output via the BMP MEM-AP
    let output = Command::new("timeout")
        .args([
            // `-k 5`: SIGKILL 5s after SIGTERM (probe-rs blocked on the BMP
            // socket ignores SIGTERM and would otherwise park forever).
            "-k",
            "5",
            "15",
            "probe-rs",
            "attach",
            "--probe",
            &probe_arg,
            "--chip-description-path",
            chip_yaml.to_str().unwrap(),
            "--chip",
            "essiun-rp2040",
            "--protocol",
            "swd",
            "--no-location",
            fw_elf.to_str().unwrap(),
        ])
        .output()
        .expect("failed to run probe-rs attach");

    let _ = server.kill();
    let _ = server.wait();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}{}", stdout, stderr);
    eprintln!("probe-rs attach output:\n{}", combined);

    // attach should NOT flash (no "Finished" message)
    assert!(
        !combined.contains("Finished"),
        "attach should not flash firmware, but saw 'Finished': {}",
        combined
    );

    // RTT output should still be readable (firmware is already running)
    assert!(
        combined.contains("Hello RTT!"),
        "expected 'Hello RTT!' from running firmware via attach: {}",
        combined
    );
}
