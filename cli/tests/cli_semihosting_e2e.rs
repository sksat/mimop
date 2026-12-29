use std::{path::PathBuf, process::Command};

fn target_installed_for(target: &str) -> bool {
    let output = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    assert!(output.status.success());
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        .join("lib/rustlib")
        .join(target)
        .exists()
}

fn target_installed() -> bool {
    target_installed_for("thumbv6m-none-eabi")
}

fn example_target(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn output(out: &std::process::Output) -> String {
    format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn example(name: &str, board: &str, args: &[&str]) -> std::process::Output {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../examples")
        .join(name);
    Command::new("cargo")
        .current_dir(dir)
        .arg("test")
        .arg("--locked")
        .args(args)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .env("CARGO_TARGET_DIR", example_target(name))
        .env(
            "CARGO_TARGET_THUMBV6M_NONE_EABI_RUNNER",
            format!(
                "{} test-runner --board {board}",
                env!("CARGO_BIN_EXE_mimop")
            ),
        )
        .output()
        .unwrap()
}

#[test]
fn semihosting_hello_cargo_runner() {
    if !target_installed() {
        eprintln!("skipped: thumbv6m-none-eabi target unavailable");
        return;
    }
    for board in ["pico", "pico2"] {
        let out = example("semihosting-hello", board, &["--test", "hello"]);
        assert!(out.status.success(), "{}", output(&out));
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("Hello from semihosting!"),
            "{}",
            output(&out)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Hello on stderr!"),
            "{}",
            output(&out)
        );
    }
    let out = example(
        "semihosting-hello",
        "pico",
        &["--test", "hello", "--", "foo", "--bar"],
    );
    assert!(out.status.success(), "{}", output(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line.starts_with("cmdline: hello-") && line.ends_with(" foo --bar")),
        "{}",
        output(&out)
    );
    let out = example(
        "semihosting-hello",
        "pico",
        &[
            "--test",
            "hello",
            "--",
            "--help",
            "--timeout",
            "1",
            "--verbose",
        ],
    );
    assert!(out.status.success(), "{}", output(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line.starts_with("cmdline: hello-")
                && line.ends_with(" --help --timeout 1 --verbose")),
        "{}",
        output(&out)
    );
    let out = example(
        "semihosting-hello",
        "pico",
        &["--test", "fail", "--", "--help"],
    );
    assert!(!out.status.success(), "{}", output(&out));
    let out = example("semihosting-hello", "pico", &["--test", "fail"]);
    assert!(!out.status.success(), "{}", output(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("exit status: 1"),
        "{}",
        output(&out)
    );

    let built = example("semihosting-hello", "pico", &["--no-run"]);
    assert!(built.status.success(), "{}", output(&built));
    let deps = example_target("semihosting-hello").join("thumbv6m-none-eabi/debug/deps");
    let find_elf = |prefix: &str| {
        std::fs::read_dir(&deps)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(prefix)
                    && path.extension().is_none()
            })
            .unwrap()
    };
    let elf = find_elf("hello-");
    let fail_elf = find_elf("fail-");
    let bin = env!("CARGO_BIN_EXE_mimop");
    let exit42_elf = find_elf("exit42-");
    let halt_elf = find_elf("halt-");
    let exception_elf = find_elf("exception-");
    for board in ["pico", "pico2"] {
        for (elf, code, marker) in [
            (&fail_elf, 1, "intentional failure"),
            (&exit42_elf, 42, ""),
            (&halt_elf, 101, "HALTED:"),
            (&exception_elf, 0, "exception handler ran"),
        ] {
            let out = Command::new(bin)
                .args(["test-runner", "--board", board])
                .arg(elf)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(code), "{board}: {}", output(&out));
            assert!(output(&out).contains(marker), "{board}: {}", output(&out));
        }
        let out = Command::new(bin)
            .args(["test-runner", "--board", board, "--timeout", "0tick"])
            .arg(&elf)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(124), "{board}: {}", output(&out));
        assert!(output(&out).contains("TIMEOUT:"), "{}", output(&out));
    }
    // Opting into architectural delivery runs cortex-m-rt's HardFault
    // handler (an endless loop), so the run ends at the tick limit.
    let deliver = Command::new(bin)
        .args([
            "test-runner",
            "--board",
            "pico2",
            "--fault-policy",
            "deliver",
            "--timeout",
            "1000000tick",
        ])
        .arg(&halt_elf)
        .output()
        .unwrap();
    assert_eq!(deliver.status.code(), Some(124), "{}", output(&deliver));
    for board in ["xiao-rp2040", "xiao-rp2350"] {
        let out = Command::new(bin)
            .args(["test-runner", "--board", board])
            .arg(&elf)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{board}: {}", output(&out));
    }
    let plain_run = Command::new(bin)
        .args(["run", "--board", "pico2"])
        .arg(&elf)
        .output()
        .unwrap();
    assert!(
        output(&plain_run).contains("hint: BKPT 0xAB is a semihosting call"),
        "{}",
        output(&plain_run)
    );
    let timeout = Command::new(bin)
        .args(["test-runner", "--timeout", "0tick"])
        .arg(&elf)
        .output()
        .unwrap();
    assert_eq!(timeout.status.code(), Some(124), "{}", output(&timeout));
    let run = Command::new(bin)
        .arg("run")
        .arg(&elf)
        .arg("--semihosting")
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(0), "{}", output(&run));
    let fault_policy = Command::new(bin)
        .arg("run")
        .arg(&elf)
        .args([
            "--semihosting",
            "--board",
            "pico2",
            "--fault-policy",
            "halt",
        ])
        .output()
        .unwrap();
    assert_eq!(
        fault_policy.status.code(),
        Some(0),
        "{}",
        output(&fault_policy)
    );
    let rp2040_policy = Command::new(bin)
        .arg("run")
        .arg(&elf)
        .args(["--semihosting", "--fault-policy", "halt"])
        .output()
        .unwrap();
    assert_eq!(
        rp2040_policy.status.code(),
        Some(0),
        "{}",
        output(&rp2040_policy)
    );
    assert!(
        String::from_utf8_lossy(&rp2040_policy.stdout).contains("Hello from semihosting!"),
        "{}",
        output(&rp2040_policy)
    );
    let check = Command::new(bin)
        .arg("check")
        .arg(&elf)
        .args(["--semihosting", "--expect-no-halt"])
        .output()
        .unwrap();
    assert_eq!(check.status.code(), Some(0), "{}", output(&check));
    let expect_halt = Command::new(bin)
        .arg("check")
        .arg(&elf)
        .args(["--semihosting", "--expect-halt"])
        .output()
        .unwrap();
    assert_eq!(
        expect_halt.status.code(),
        Some(1),
        "{}",
        output(&expect_halt)
    );
    let fail_run = Command::new(bin)
        .arg("run")
        .arg(&fail_elf)
        .arg("--semihosting")
        .output()
        .unwrap();
    assert_eq!(fail_run.status.code(), Some(1), "{}", output(&fail_run));
}

#[test]
fn defmt_test_cargo_runner() {
    if !target_installed() {
        eprintln!("skipped: thumbv6m-none-eabi target unavailable");
        return;
    }
    let out = example("defmt-test-hello", "pico", &["--test", "integration"]);
    assert!(out.status.success(), "{}", output(&out));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("all tests passed!"), "{}", output(&out));
    let out = example(
        "defmt-test-hello",
        "pico",
        &["--test", "integration", "--features", "fail"],
    );
    assert!(!out.status.success(), "{}", output(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("intentional failure"),
        "{}",
        output(&out)
    );
}

#[test]
fn direct_cli_errors() {
    let bin = env!("CARGO_BIN_EXE_mimop");
    let unsupported = Command::new(bin)
        .args(["test-runner", "--board", "arduino-uno", "missing.elf"])
        .output()
        .unwrap();
    assert_eq!(
        unsupported.status.code(),
        Some(2),
        "{}",
        output(&unsupported)
    );
    assert!(
        String::from_utf8_lossy(&unsupported.stderr).contains("semihosting is not supported"),
        "{}",
        output(&unsupported)
    );
    let conflict = Command::new(bin)
        .args(["run", "missing.elf", "--semihosting", "--gdb", "1234"])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(2), "{}", output(&conflict));
    let ignored = Command::new(bin)
        .args(["run", "missing.elf", "--semihosting", "--press-button", "0"])
        .output()
        .unwrap();
    assert_eq!(ignored.status.code(), Some(2), "{}", output(&ignored));
    assert!(
        String::from_utf8_lossy(&ignored.stderr).contains("--press-button"),
        "{}",
        output(&ignored)
    );
}

#[test]
fn thumbv8m_cargo_runner() {
    if !target_installed_for("thumbv8m.main-none-eabihf") {
        eprintln!("skipped: thumbv8m.main-none-eabihf target unavailable");
        return;
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/semihosting-hello");
    let target = "thumbv8m.main-none-eabihf";
    let target_dir = example_target("semihosting-hello-v8m");
    let build = Command::new("cargo")
        .current_dir(&dir)
        .args(["test", "--locked", "--no-run", "--target", target])
        .env("CARGO_TARGET_DIR", &target_dir)
        .env(
            "CARGO_TARGET_THUMBV8M_MAIN_NONE_EABIHF_RUNNER",
            format!("{} test-runner --board pico2", env!("CARGO_BIN_EXE_mimop")),
        )
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", output(&build));
    let deps = target_dir.join(target).join("debug/deps");
    for board in ["pico2", "xiao-rp2350"] {
        for (prefix, code) in [("hello-", 0), ("fail-", 1), ("exception-", 0)] {
            let elf = std::fs::read_dir(&deps)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| {
                    p.file_name().unwrap().to_string_lossy().starts_with(prefix)
                        && p.extension().is_none()
                })
                .unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
                .args(["test-runner", "--board", board])
                .arg(elf)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(code), "{board}: {}", output(&out));
            if prefix == "exception-" {
                assert!(
                    output(&out).contains("exception handler ran"),
                    "{}",
                    output(&out)
                );
            }
        }
    }
}

#[test]
fn device_rejections() {
    let tmp = mimop_testkit::scratch::ScratchDir::new("device-rejections");
    let spec = "24c02,scl=PB8,sda=PB9";
    std::fs::write(
        tmp.join("f.toml"),
        format!("firmware='fw.elf'\ndevice=['{spec}']\n"),
    )
    .unwrap();
    let reject = |args: &[&str], message: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(tmp.join("."))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{}", output(&out));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{}",
            output(&out)
        );
    };
    reject(
        &["check", "--load-state", "s", "--fixture", "f.toml"],
        "error: fixture devices cannot be used with --load-state",
    );
    reject(
        &["run", "fw.elf", "--semihosting", "--device", spec],
        "--device / fixture device",
    );
    reject(
        &["check", "fw.elf", "--semihosting", "--fixture", "f.toml"],
        "--device / fixture device",
    );
}
