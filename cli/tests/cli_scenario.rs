#![cfg(feature = "scenario")]
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use mimop::record::signal::{SignalKind, Value};
use mimop::record::vcd::reader::VcdCapture;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn fixture(name: &str) -> PathBuf {
    root().join("tests/fixtures/scenario").join(name)
}
fn example(name: &str) -> PathBuf {
    root().join("../examples/scenarios").join(name)
}
/// Unique per call: tests run in parallel and several build the same
/// firmware, so a shared directory lets one test read a half-written ELF.
fn scratch(name: &str) -> mimop_testkit::scratch::ScratchDir {
    mimop_testkit::scratch::ScratchDir::new(&format!("scenario-{name}"))
}
fn tool(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}
fn checked(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "build failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn build(name: &str) -> Option<(mimop_testkit::scratch::ScratchDir, PathBuf)> {
    let dir = scratch(name);
    let elf = dir.join(format!("{name}.elf"));
    if name == "uno" {
        if !tool("clang") || !tool("avr-ld") {
            mimop_testkit::toolchain::require_toolchain_or_skip("AVR toolchain unavailable");
            return None;
        }
        let probe = Command::new("clang")
            .args([
                "--target=avr",
                "-mmcu=atmega328p",
                "-x",
                "assembler",
                "-c",
                "-",
                "-o",
                "/dev/null",
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        if !probe.status.success() {
            mimop_testkit::toolchain::require_toolchain_or_skip("clang AVR target unavailable");
            return None;
        }
        checked(
            Command::new("clang")
                .args([
                    "--target=avr",
                    "-mmcu=atmega328p",
                    "-nostdlib",
                    "-Wl,-e,__start",
                ])
                .arg(fixture("uno.S"))
                .arg("-o")
                .arg(&elf),
        );
    } else {
        if ["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]
            .iter()
            .any(|t| !tool(t))
        {
            mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
            return None;
        }
        let source = if name == "press" {
            root().join("../examples/press/press.c")
        } else {
            fixture(&format!("{name}.c"))
        };
        let c_obj = dir.join(format!("{name}.o"));
        let startup_obj = dir.join("startup.o");
        checked(
            Command::new("arm-none-eabi-gcc")
                .args([
                    "-mcpu=cortex-m0plus",
                    "-mthumb",
                    "-nostdlib",
                    "-ffreestanding",
                    "-Os",
                    "-I",
                ])
                .arg(fixture(""))
                .arg("-c")
                .arg(source)
                .arg("-o")
                .arg(&c_obj),
        );
        checked(
            Command::new("arm-none-eabi-as")
                .args(["-mcpu=cortex-m0plus", "-mthumb"])
                .arg(fixture("_startup.s"))
                .arg("-o")
                .arg(&startup_obj),
        );
        checked(
            Command::new("arm-none-eabi-ld")
                .arg("-T")
                .arg(root().join("../soc/rp2040/tests/firmware/minimal.ld"))
                .arg(&startup_obj)
                .arg(&c_obj)
                .arg("-o")
                .arg(&elf),
        );
    }
    Some((dir, elf))
}
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .unwrap()
}
fn run_example(fw: &Path, script: &Path, extras: &[&str]) -> Output {
    let mut args = vec![
        "run",
        fw.to_str().unwrap(),
        "--scenario",
        script.to_str().unwrap(),
    ];
    if fw.file_stem().unwrap() == "uno" {
        args.extend(["--board", "arduino-uno"]);
    }
    args.extend(extras);
    let start = Instant::now();
    let output = run(&args);
    eprintln!(
        "{} wall time: {:.3}s",
        script.display(),
        start.elapsed().as_secs_f64()
    );
    output
}
fn passed(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("scenario passed"));
}
fn json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn scenario_types_matches_golden() {
    let output = run(&["scenario-types"]);
    let types = String::from_utf8_lossy(&output.stdout);
    for name in ["LED1", "LED2", "LED3", "LED4", "B1", "B2", "B3", "B4"] {
        assert!(types.contains(&format!("{name:?}")));
    }
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        std::fs::read(root().join("../scenario-ts/mimop-scenario.d.ts")).unwrap(),
        "regenerate with: cargo run -p mimop-cli -- scenario-types > scenario-ts/mimop-scenario.d.ts"
    );
}
#[test]
fn examples_pass() {
    for (name, script) in [
        ("s1", "s1_ready_press.ts"),
        ("s2", "s2_debounce.ts"),
        ("s3", "s3_adc_uart.ts"),
        ("s6", "s6_mirror_monitor.ts"),
        ("s7", "fault_watchdog.ts"),
        ("uno", "uno_button_led.ts"),
    ] {
        let Some((_fw_dir, fw)) = build(name) else {
            continue;
        };
        let output = run_example(&fw, &example(script), &[]);
        passed(&output);
    }
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(
        root().join("../board/nucleo-f411re").to_str().unwrap(),
        "irq_demo",
    ) else {
        return;
    };
    let dir = scratch("nucleo-irq-demo");
    let fw = dir.join("irq_demo.elf");
    std::fs::write(&fw, elf).unwrap();
    let output = run_example(
        &fw,
        &example("nucleo_irq_echo_b1.ts"),
        &["--board", "nucleo-f411re"],
    );
    passed(&output);
}
#[test]
fn fault_noise_example_records_and_replays() {
    let Some((_fw_dir, fw)) = build("s1") else {
        return;
    };
    let dir = scratch("fault-noise-replay");
    let record = dir.join("replay.toml");
    let timeout = "10000000";
    let first = run_example(
        &fw,
        &example("fault_noise.ts"),
        &[
            "--timeout",
            &format!("{timeout}tick"),
            "--verbose",
            "--record-input",
            record.to_str().unwrap(),
        ],
    );
    passed(&first);
    assert!(String::from_utf8_lossy(&first.stderr).contains("fault applied at tick"));
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains("uart-rx-error"), "{text}");
    assert!(text.contains("sram-xor"), "{text}");
    let replay = run(&[
        "run",
        fw.to_str().unwrap(),
        "--input",
        record.to_str().unwrap(),
        "--timeout",
        &format!("{timeout}tick"),
    ]);
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(first.stdout, replay.stdout);
    let stdout = String::from_utf8_lossy(&first.stdout);
    assert!(
        stdout.contains("ready") && stdout.contains("pressed"),
        "{stdout}"
    );
}
#[test]
fn failure_and_input_errors() {
    let Some((_fw_dir, fw)) = build("s6") else {
        return;
    };
    let script = fixture("s6_too_tight.ts");
    let report_dir = scratch("negative");
    let report = report_dir.join("report.json");
    let output = run_example(
        &fw,
        &script,
        &["--scenario-report", report.to_str().unwrap()],
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("MonitorViolation") && stderr.contains("s6_too_tight.ts:4:"),
        "{stderr}"
    );
    assert!(
        stderr.contains("rise(gpio3) -> rise(gpio4) within 10us"),
        "{stderr}"
    );
    let data = json(&report);
    assert_eq!(data["passed"], false);
    assert_eq!(data["seed"], 0);
    assert_eq!(data["failure"]["kind"], "MonitorViolation");
    assert_eq!(
        data["failure"]["condition"],
        "rise(gpio3) -> rise(gpio4) within 10us"
    );
    assert_eq!(data["failure"]["site"]["line"], 4);
    let bad = run_example(&fw, &script, &["--steps", "10"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--steps"));
    let compile_dir = scratch("bad-ts");
    let compile = compile_dir.join("bad.ts");
    std::fs::write(&compile, "export default async function(s) { const = ; }\n").unwrap();
    let output = run_example(&fw, &compile, &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("bad.ts:1:"));
}
#[test]
fn explicit_zero_timeout_stops_scenario_at_initial_boundary() {
    let Some((_fw_dir, fw)) = build("s6") else {
        return;
    };
    let output = run_example(&fw, &fixture("s6_too_tight.ts"), &["--timeout", "0tick"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("RunLimit"), "{stderr}");
    assert!(stderr.contains("tick 0"), "{stderr}");
}
#[test]
fn unbounded_wait_reports_source_and_no_deadline() {
    let Some((_fw_dir, fw)) = build("s6") else {
        return;
    };
    let dir = scratch("unbounded_wait");
    let source = dir.join("pending.ts");
    std::fs::write(
        &source,
        "export default async function (s) {\n  await s.wait(s.gpio(9).rise());\n}\n",
    )
    .unwrap();
    let output = run_example(&fw, &source, &["--timeout", "20tick"]);
    assert_eq!(output.status.code(), Some(1));
    let report = String::from_utf8_lossy(&output.stderr);
    assert!(report.contains("RunLimit"), "{report}");
    assert!(report.contains("pending: rise(gpio9)"), "{report}");
    assert!(report.contains(".ts:2:"), "{report}");
    assert!(report.contains("deadline: none"), "{report}");
}
#[test]
fn determinism_vcd_and_replay() {
    let Some((_s2_dir, s2)) = build("s2") else {
        return;
    };
    let dir = scratch("determinism");
    let first = dir.join("first.json");
    let second = dir.join("second.json");
    let third = dir.join("third.json");
    for (seed, path) in [("42", &first), ("42", &second), ("43", &third)] {
        passed(&run_example(
            &s2,
            &example("s2_debounce.ts"),
            &["--seed", seed, "--scenario-report", path.to_str().unwrap()],
        ));
    }
    assert_eq!(
        std::fs::read(&first).unwrap(),
        std::fs::read(&second).unwrap()
    );
    assert_eq!(json(&third)["passed"], true);
    assert_ne!(json(&first)["inputs"], json(&third)["inputs"]);
    let Some((_s1_dir, s1)) = build("s1") else {
        return;
    };
    let vcd = dir.join("s1.vcd");
    let report = dir.join("s1.json");
    let replay = dir.join("s1.toml");
    let output = run_example(
        &s1,
        &example("s1_ready_press.ts"),
        &[
            "--vcd",
            vcd.to_str().unwrap(),
            "--scenario-report",
            report.to_str().unwrap(),
            "--record-input",
            replay.to_str().unwrap(),
        ],
    );
    passed(&output);
    assert_eq!(json(&report)["passed"], true);
    let capture = VcdCapture::parse(&std::fs::read_to_string(vcd).unwrap()).unwrap();
    let gpio = capture
        .vars
        .iter()
        .position(|v| v.canonical_signal() == Some(SignalKind::Pad(25)))
        .unwrap();
    let edge = capture
        .changes
        .iter()
        .find(|c| c.var == gpio && c.value == Value::V1)
        .unwrap();
    let tick =
        (u128::from(edge.time) * capture.timescale_fs * 125_000_000 / 1_000_000_000_000_000) as u64;
    let data = json(&report);
    let event_tick = data["log"][0][0].as_u64().unwrap();
    assert_eq!(tick, event_tick);
    let end = data["end_tick"].as_u64().unwrap();
    let output_again = run(&[
        "run",
        s1.to_str().unwrap(),
        "--input",
        replay.to_str().unwrap(),
        "--timeout",
        &format!("{}tick", end.saturating_add(100_000)),
    ]);
    assert_eq!(
        output_again.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output_again.stderr)
    );
    assert_eq!(output.stdout, output_again.stdout);
}
#[test]
fn scenario_fault_recording_replays_uart_and_gpio() {
    let Some((_fw_dir, fw)) = build("s1") else {
        return;
    };
    let dir = scratch("fault-replay");
    let script = dir.join("fault.ts");
    let recording = dir.join("fault.toml");
    let report = dir.join("fault.json");
    let source = std::fs::read_to_string(example("s1_ready_press.ts")).unwrap();
    std::fs::write(
        &script,
        source.replace(
            "s.gpio(2).set(true);",
            "s.fault.sramXor(0x20000100, 1);\n  s.gpio(2).set(true);",
        ),
    )
    .unwrap();
    let first = run_example(
        &fw,
        &script,
        &[
            "--record-input",
            recording.to_str().unwrap(),
            "--scenario-report",
            report.to_str().unwrap(),
            "--verbose",
        ],
    );
    passed(&first);
    assert!(
        std::fs::read_to_string(&recording)
            .unwrap()
            .contains("sram-xor")
    );
    let end = json(&report)["end_tick"].as_u64().unwrap();
    let second = run(&[
        "run",
        fw.to_str().unwrap(),
        "--input",
        recording.to_str().unwrap(),
        "--timeout",
        &format!("{}tick", end.saturating_add(100_000)),
        "--verbose",
    ]);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(first.stdout, second.stdout);
    let gpio_line = |output: &Output| {
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find(|line| line.starts_with("GPIO:"))
            .map(str::to_owned)
    };
    assert_eq!(gpio_line(&first), gpio_line(&second));
}
#[test]
fn check_scenario_and_assert() {
    let Some((_fw_dir, fw)) = build("s1") else {
        return;
    };
    let output = run(&[
        "check",
        fw.to_str().unwrap(),
        "--scenario",
        example("s1_ready_press.ts").to_str().unwrap(),
        "--assert",
        "!halted",
    ]);
    passed(&output);
    let fail = run(&[
        "check",
        fw.to_str().unwrap(),
        "--scenario",
        example("s1_ready_press.ts").to_str().unwrap(),
        "--assert",
        "halted",
    ]);
    assert_eq!(fail.status.code(), Some(1));
}
#[test]
fn typecheck_examples_if_available() {
    // Opt-in: the frontend CI job type-checks these examples with the web
    // workspace's TypeScript; a global `tsc` (present on CI runners) lacks
    // the example's type packages.
    let Ok(tsc) = std::env::var("MIMOP_TSC") else {
        eprintln!("skipping: set MIMOP_TSC to type-check the scenario examples");
        return;
    };
    if !tool(&tsc) {
        eprintln!("skipping: {tsc} unavailable");
        return;
    }
    checked(Command::new(tsc).arg("-p").arg(example("tsconfig.json")));
}

#[test]
fn scenario_components_errors() {
    let dir = scratch("components");
    let script = dir.join("components.ts");
    let fw = dir.join("fw.bin");
    std::fs::write(&fw, [0; 8]).unwrap();
    for (spec, message) in [
        ("bogus", "components.ts: component \"bogus\":"),
        ("24c02,scl=PB8,sda=PB9", "does not support --component"),
    ] {
        std::fs::write(
            &script,
            format!("export const components=['{spec}']; export default async s => {{}}"),
        )
        .unwrap();
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--board",
            "pico",
            "--scenario",
            script.to_str().unwrap(),
        ]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(message), "{err}");
    }
}

#[test]
fn h7_adc_input_and_scenario() {
    if !tool("arm-none-eabi-gcc") {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return;
    }
    let dir = scratch("h7-adc");
    let elf = dir.join("adc.elf");
    checked(
        Command::new("arm-none-eabi-gcc")
            .args([
                "-mcpu=cortex-m7",
                "-mthumb",
                "-nostdlib",
                "-Wl,-Ttext=0x08000000,-e,0x08000009",
            ])
            .arg(fixture("h7_adc.S"))
            .arg("-o")
            .arg(&elf),
    );
    for (flag, file, script) in [
        (
            "--input",
            "input.toml",
            "version = 1\n[[event]]\ntick = 0\nadc = 15\nvolts = 1.65\n[[event]]\ntick = 0\nadc = 22\nvolts = 0.825\n",
        ),
        (
            "--scenario",
            "adc.ts",
            r#"import type { Scenario } from "mimop-scenario";
 export default async function(s: Scenario<"nucleo-h743zi2">) {
 s.adc(15).setVolts(1.65);
 s.adc(22).setMillivolts(825);
 await s.sleep("100us");
 }"#,
        ),
    ] {
        let path = dir.join(file);
        std::fs::write(&path, script).unwrap();
        checked(
            Command::new(env!("CARGO_BIN_EXE_mimop"))
                .arg("check")
                .arg(&elf)
                .args(["--board", "nucleo-h743zi2", flag])
                .arg(path)
                .args([
                    "--timeout",
                    "20000tick",
                    "--expect-no-halt",
                    "--assert",
                    "r4 == 32768",
                    "--assert",
                    "r5 == 16384",
                ]),
        );
    }
}

#[test]
fn h7_adc_input_help() {
    let out = run(&["run", "--help"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("2–19 and 22–31"));
}

#[test]
fn project_matches_explicit_run_and_check() {
    let Some((dir, fw)) = build("press") else {
        return;
    };
    let outside = scratch("outside");
    let manifest = dir.join("mimop.toml");
    let script = dir.join("press.ts");
    for file in ["mimop.toml", "press.ts"] {
        std::fs::copy(root().join("../examples/press").join(file), dir.join(file)).unwrap();
    }
    let invoke = |cmd: &str, cwd: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(cwd)
            .env_remove("MIMOP_RP2040_BOOTROM")
            .args([cmd, "--verbose"])
            .args(args)
            .output()
            .unwrap()
    };
    for cmd in ["run", "check"] {
        let expected = invoke(
            cmd,
            outside.path(),
            &[
                fw.to_str().unwrap(),
                "--board",
                "pico",
                "--component",
                "button,pin=GP2,name=Press",
                "--scenario",
                script.to_str().unwrap(),
                "--seed",
                "42",
            ],
        );
        assert!(expected.status.success(), "{expected:?}");
        assert!(String::from_utf8_lossy(&expected.stderr).contains("Tick: "));
        for actual in [
            invoke(cmd, dir.path(), &[]),
            invoke(cmd, outside.path(), &[dir.path().to_str().unwrap()]),
            invoke(cmd, outside.path(), &[manifest.to_str().unwrap()]),
        ] {
            assert_eq!(actual, expected);
        }
        for path in [".", "absent.elf"] {
            let out = invoke(cmd, outside.path(), &[path]);
            assert!(
                !out.status.success()
                    && String::from_utf8_lossy(&out.stderr).contains("mimop.toml"),
                "{out:?}"
            );
        }
    }
    for (args, why) in [
        (vec!["--board", "pico2"], "--board"),
        (vec!["--component", "button,pin=GP2,name=B"], "already used"),
        (vec![".", "--load-state", "foo"], "--load-state"),
    ] {
        let out = invoke("run", dir.path(), &args);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(why),
            "{out:?}"
        );
    }
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace(
            "[[components]]",
            "revision='A2'\nboot='rom-flash'\n[[components]]",
        )
        .replace("press.ts", "bad.ts"),
    )
    .unwrap();
    let boot = invoke(
        "run",
        dir.path(),
        &["--scenario", "press.ts", "--revision", "B2"],
    );
    assert!(
        String::from_utf8_lossy(&boot.stderr).contains("--bootrom"),
        "{boot:?}"
    );
    let out = invoke(
        "check",
        dir.path(),
        &[
            "--scenario",
            "press.ts",
            "--revision",
            "B2",
            "--boot",
            "direct",
            "--seed",
            "0",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("seed 0"),
        "{out:?}"
    );
    std::fs::write(&manifest, text.replace("GP2", "GP999")).unwrap();
    let bad = invoke("check", dir.path(), &[]);
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("switch"),
        "{bad:?}"
    );
}

#[cfg(unix)]
#[test]
fn project_rejects_external_symlinks() {
    let dir = scratch("escape");
    let other = scratch("target");
    std::fs::write(other.join("fw"), "").unwrap();
    std::os::unix::fs::symlink(other.join("fw"), dir.join("fw")).unwrap();
    std::fs::write(
        dir.join("mimop.toml"),
        "format_version=1\nname='test'\n[[boards]]\nid='b'\ntype='pico'\nfirmware='fw'",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .current_dir(dir.path())
        .arg("run")
        .output()
        .unwrap();
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("outside"),
        "{out:?}"
    );
}

#[test]
fn wire_slave_records_and_replays_host_write() {
    let Some(hex) = mimop_testkit::firmware::build_pio_hex(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../soc/atmega328p"),
        "slave_receiver",
    ) else {
        return;
    };
    let dir = scratch("wire");
    let firmware = dir.join("uno.hex");
    let scenario = dir.join("write.ts");
    let recording = dir.join("input.toml");
    std::fs::write(&firmware, hex).unwrap();
    std::fs::write(
        &scenario,
        r#"export default async function (s) {
        await s.sleep("2ms");
        s.i2c({bus: 0, address: 8, write: [120, 42], hz: 100000});
        await s.wait(s.uart(0).line("x42"), {within: "20ms"});
    }"#,
    )
    .unwrap();
    passed(&run_example(
        &firmware,
        &scenario,
        &["--record-input", recording.to_str().unwrap()],
    ));
    let output = run(&[
        "run",
        firmware.to_str().unwrap(),
        "--board",
        "arduino-uno",
        "--input",
        recording.to_str().unwrap(),
        "--timeout",
        "20ms",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("x42"));
}

#[test]
fn reads_pixels_after_pio_reset_gap() {
    let Some(bytes) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "ws2812_strip")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ws2812_strip");
        return;
    };
    let dir = scratch("ws2812");
    let fw = dir.path().join("strip.elf");
    std::fs::write(&fw, bytes).unwrap();
    passed(&run_example(
        &fw,
        &fixture("ws2812.ts"),
        &["--component", "ws2812,pin=GP16,width=4,height=2"],
    ));
}
