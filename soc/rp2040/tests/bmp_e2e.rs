//! BMP remote server E2E tests.
//!
//! Tests that probe-rs can connect to essiun's BMP server and
//! enumerate the emulated ARM debug port and access ports.

use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// Serializes the BMP E2E tests within this test binary.
///
/// Each test spawns an essiun BMP server plus a `probe-rs` client and gives the
/// client a hard wall-clock budget (`timeout ...`). Running them concurrently
/// makes them contend for CPU and blows that budget, so they are run one at a
/// time even under the default test parallelism.
static TEST_MUTEX: Mutex<()> = Mutex::new(());

/// Lock [`TEST_MUTEX`], ignoring poisoning so that one failing test does not
/// cascade into spurious failures in the others.
fn serialize() -> std::sync::MutexGuard<'static, ()> {
    TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner())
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

    // Find essiun binary — it's in target/debug/ (sibling of target/debug/deps/)
    let test_exe = std::env::current_exe().ok()?;
    let target_dir = test_exe.parent()?.parent()?; // target/debug/
    let essiun = target_dir.join("essiun");
    if !essiun.exists() {
        // Pin the working directory: the test harness' cwd is not guaranteed to
        // be inside the workspace, and an inherited cwd would pick up a
        // different (or no) workspace root.
        Command::new("cargo")
            .args(["build", "-p", "essiun-cli"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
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
        let mut child = Command::new(&essiun)
            .args(["run", elf_path.to_str()?, "--bmp", &port.to_string()])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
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
                eprintln!(
                    "BMP server on port {} exited early with status: {:?} (attempt {}/{})",
                    port, status, attempt, PORT_RETRIES
                );
                if let Some(mut stderr) = child.stderr.take() {
                    let mut s = String::new();
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut s);
                    eprintln!("Server stderr: {}", s);
                }
            }
        }
    }
    None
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
