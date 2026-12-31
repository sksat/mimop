use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "support/arm.rs"]
mod arm;
use arm::arm_elf_image;

const LOAD_ADDR: u32 = 0x2000_0000;
const NUCLEO_LOAD_ADDR: u32 = 0x0800_0000;
const TBMAN: u32 = 0x4006_c000;
const RP2350_TBMAN: u32 = 0x4016_0000;
const LPTIM1: u32 = 0x4000_7c00;
const WARNING: &str = "warning: lenient MMIO: unmodelled register 0x4006c000 in TBMAN (0x4006c000) treated as a plain register; first access: read32 at 0x4006c000, tick 1, pc 0x20000042";
const RP2350_WARNING: &str = "warning: lenient MMIO: unmodelled register 0x40160000 in TBMAN (0x40160000) treated as a plain register; first access: read32 at 0x40160000, tick 1, pc 0x20000042";
const NUCLEO_WARNING: &str = "warning: lenient MMIO: unmodelled register 0x40003400 in I2S2ext (0x40003400) treated as a plain register; first access: read32 at 0x40003400, tick 1, pc 0x08000042";

#[derive(Clone, Copy)]
enum Firmware {
    Loop,
    Halt,
    SemihostExit,
}

fn arm_elf(firmware: Firmware) -> Vec<u8> {
    let (instructions, literals): (&[u16], &[u32]) = match firmware {
        Firmware::Loop => (&[0x4901, 0x6808, 0xe7fe, 0x0000], &[TBMAN]),
        Firmware::Halt => (&[0x4901, 0x6808, 0xde00, 0x0000], &[TBMAN]),
        Firmware::SemihostExit => (
            &[0x4903, 0x6808, 0x2018, 0x4901, 0xbeab, 0xe7fe],
            &[0x0002_0026, TBMAN],
        ),
    };
    arm_elf_image(LOAD_ADDR, 0x2004_0000, instructions, literals)
}

fn rp2350_loop_elf() -> Vec<u8> {
    arm_elf_image(
        LOAD_ADDR,
        0x2004_0000,
        &[0x4901, 0x6808, 0xe7fe, 0x0000],
        &[RP2350_TBMAN],
    )
}

fn nucleo_loop_elf() -> Vec<u8> {
    arm_elf_image(
        NUCLEO_LOAD_ADDR,
        0x2002_0000,
        &[0x4901, 0x6808, 0xe7fe, 0x0000],
        &[0x4000_3400],
    )
}

fn stm32_unmodelled_loop_elf() -> Vec<u8> {
    arm_elf_image(
        NUCLEO_LOAD_ADDR,
        0x2000_9000,
        &[0x4901, 0x6808, 0xe7fe, 0x0000],
        &[LPTIM1],
    )
}

#[test]
fn nucleo_g071rb_lenient_mmio_warning() {
    check_stm32_unmodelled("nucleo-g071rb", "STM32G071");
}

#[test]
fn nucleo_l476rg_lenient_mmio_warning() {
    check_stm32_unmodelled("nucleo-l476rg", "STM32L476");
}

fn check_stm32_unmodelled(board: &str, soc: &str) {
    let dir = mimop_testkit::scratch::ScratchDir::new(&format!("cli-mmio-{board}"));
    let path = dir.join("loop.elf");
    std::fs::write(&path, stm32_unmodelled_loop_elf()).unwrap();
    let elf = path.to_str().unwrap();
    let strict = run(&["run", elf, "--board", board, "--steps", "2"]);
    assert!(!strict.status.success(), "{}", stderr(&strict));
    assert!(
        stderr(&strict).contains(&format!("unimplemented {soc} peripheral LPTIM1")),
        "{}",
        stderr(&strict)
    );
    let lenient = run(&[
        "run", elf, "--board", board, "--steps", "2", "--mmio", "lenient",
    ]);
    assert!(lenient.status.success(), "{}", stderr(&lenient));
    assert!(
        stderr(&lenient).contains("lenient MMIO:"),
        "{}",
        stderr(&lenient)
    );
}

fn write_firmware(dir: &Path, name: &str, firmware: Firmware) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, arm_elf(firmware)).unwrap();
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .expect("run mimop")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_single_lenient_warning(output: &Output, warning: &str) {
    let stderr = stderr(output);
    assert_eq!(
        stderr.matches("warning: lenient MMIO:").count(),
        1,
        "{stderr}"
    );
    assert!(stderr.contains(warning), "{stderr}");
}

fn assert_lenient_warning(output: &Output) {
    assert_single_lenient_warning(output, WARNING);
}

#[test]
fn strict_default_halts_and_lenient_runs_on_both_rp2040_boards() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-boards");
    let elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let elf = elf.to_str().unwrap();
    for board in ["pico", "xiao-rp2040"] {
        let strict = run(&[
            "run",
            elf,
            "--board",
            board,
            "--steps",
            "2",
            "--fault-policy",
            "halt",
        ]);
        assert_eq!(strict.status.code(), Some(1), "{}", stderr(&strict));
        assert!(stderr(&strict).contains("Unmapped"), "{}", stderr(&strict));
        assert!(
            !stderr(&strict).contains("lenient MMIO"),
            "{}",
            stderr(&strict)
        );

        let lenient = run(&[
            "run", elf, "--board", board, "--steps", "2", "--mmio", "lenient",
        ]);
        assert_eq!(lenient.status.code(), Some(0), "{}", stderr(&lenient));
        assert_lenient_warning(&lenient);
    }
}

#[test]
fn rp2350_boards_accept_lenient_mmio_on_a_real_unmodelled_slave() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-rp2350-boards");
    let path = dir.join("loop.elf");
    std::fs::write(&path, rp2350_loop_elf()).unwrap();
    let elf = path.to_str().unwrap();

    for board in ["pico2", "xiao-rp2350"] {
        let strict = run(&[
            "run",
            elf,
            "--board",
            board,
            "--steps",
            "2",
            "--fault-policy",
            "halt",
        ]);
        assert_eq!(strict.status.code(), Some(1), "{}", stderr(&strict));
        assert!(stderr(&strict).contains("Unmapped"), "{}", stderr(&strict));

        let lenient = run(&[
            "run", elf, "--board", board, "--steps", "2", "--mmio", "lenient",
        ]);
        assert_eq!(lenient.status.code(), Some(0), "{}", stderr(&lenient));
        assert_single_lenient_warning(&lenient, RP2350_WARNING);
    }
}

#[test]
fn nucleo_strict_halts_and_lenient_runs_with_a_register_warning() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-nucleo");
    let path = dir.join("loop.elf");
    std::fs::write(&path, nucleo_loop_elf()).unwrap();
    let elf = path.to_str().unwrap();

    let strict = run(&["run", elf, "--board", "nucleo-f411re", "--steps", "2"]);
    assert_eq!(strict.status.code(), Some(1), "{}", stderr(&strict));
    assert!(
        stderr(&strict).contains("unmodelled silicon address 0x40003400"),
        "{}",
        stderr(&strict)
    );
    assert!(
        !stderr(&strict).contains("lenient MMIO"),
        "{}",
        stderr(&strict)
    );

    let lenient = run(&[
        "run",
        elf,
        "--board",
        "nucleo-f411re",
        "--steps",
        "2",
        "--mmio",
        "lenient",
    ]);
    assert_eq!(lenient.status.code(), Some(0), "{}", stderr(&lenient));
    let stderr = stderr(&lenient);
    assert_eq!(stderr.matches("warning: lenient MMIO:").count(), 1);
    assert!(stderr.contains(NUCLEO_WARNING), "{stderr}");
}

#[test]
fn run_and_check_print_warnings_on_pass_failure_and_halt() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-outcomes");
    let loop_elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let halt_elf = write_firmware(dir.path(), "halt.elf", Firmware::Halt);
    let loop_elf = loop_elf.to_str().unwrap();
    let halt_elf = halt_elf.to_str().unwrap();

    let halted_run = run(&[
        "run",
        halt_elf,
        "--steps",
        "3",
        "--fault-policy",
        "halt",
        "--mmio",
        "lenient",
    ]);
    assert_eq!(halted_run.status.code(), Some(1), "{}", stderr(&halted_run));
    assert_lenient_warning(&halted_run);

    for (extra, expected) in [
        (&["--assert", "r0 == 5", "--expect-no-halt"][..], 0),
        (&["--assert", "r0 == 1", "--expect-no-halt"][..], 1),
    ] {
        let mut args = vec!["check", loop_elf, "--steps", "2", "--mmio", "lenient"];
        args.extend_from_slice(extra);
        let output = run(&args);
        assert_eq!(output.status.code(), Some(expected), "{}", stderr(&output));
        assert_lenient_warning(&output);
    }

    for (extra, expected) in [(&["--expect-halt"][..], 0), (&["--expect-no-halt"][..], 1)] {
        let mut args = vec![
            "check",
            halt_elf,
            "--steps",
            "3",
            "--fault-policy",
            "halt",
            "--mmio",
            "lenient",
        ];
        args.extend_from_slice(extra);
        let output = run(&args);
        assert_eq!(output.status.code(), Some(expected), "{}", stderr(&output));
        assert_lenient_warning(&output);
    }
}

#[test]
fn run_and_check_print_warning_once_when_post_run_recording_fails() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-record-error");
    let elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let elf = elf.to_str().unwrap();
    let record = dir.path().join("missing").join("input.toml");
    let record = record.to_str().unwrap();

    for command in ["run", "check"] {
        let output = run(&[
            command,
            elf,
            "--steps",
            "2",
            "--mmio",
            "lenient",
            "--record-input",
            record,
        ]);
        let stderr = stderr(&output);
        assert_eq!(output.status.code(), Some(2), "{command}: {stderr}");
        assert!(stderr.contains("error:"), "{command}: {stderr}");
        assert!(stderr.contains(record), "{command}: {stderr}");
        assert_lenient_warning(&output);
    }
}

#[test]
fn semihosting_exit_halt_timeout_and_check_paths_print_warnings() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-semihost");
    let loop_elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let halt_elf = write_firmware(dir.path(), "halt.elf", Firmware::Halt);
    let exit_elf = write_firmware(dir.path(), "exit.elf", Firmware::SemihostExit);
    let loop_elf = loop_elf.to_str().unwrap();
    let halt_elf = halt_elf.to_str().unwrap();
    let exit_elf = exit_elf.to_str().unwrap();

    for (elf, expected) in [(exit_elf, 0), (halt_elf, 101), (loop_elf, 124)] {
        let output = run(&[
            "run",
            elf,
            "--semihosting",
            "--timeout",
            "20tick",
            "--mmio",
            "lenient",
        ]);
        assert_eq!(output.status.code(), Some(expected), "{}", stderr(&output));
        assert_lenient_warning(&output);
    }

    for (extra, expected) in [(&["--expect-no-halt"][..], 0), (&["--expect-halt"][..], 1)] {
        let mut args = vec![
            "check",
            exit_elf,
            "--semihosting",
            "--timeout",
            "20tick",
            "--mmio",
            "lenient",
        ];
        args.extend_from_slice(extra);
        let output = run(&args);
        assert_eq!(output.status.code(), Some(expected), "{}", stderr(&output));
        assert_lenient_warning(&output);
    }

    let runner = run(&[
        "test-runner",
        "--timeout",
        "20tick",
        "--mmio",
        "lenient",
        exit_elf,
    ]);
    assert_eq!(runner.status.code(), Some(0), "{}", stderr(&runner));
    assert_lenient_warning(&runner);
}

#[cfg(feature = "scenario")]
fn write_scenario(dir: &Path) -> PathBuf {
    let path = dir.join("lenient.ts");
    std::fs::write(
        &path,
        "export default async function(s) { await s.sleep('24ns'); }\n",
    )
    .unwrap();
    path
}

#[cfg(feature = "scenario")]
#[test]
fn run_scenario_prints_lenient_warnings() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-scenario");
    let elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let scenario = write_scenario(dir.path());
    let output = run(&[
        "run",
        elf.to_str().unwrap(),
        "--scenario",
        scenario.to_str().unwrap(),
        "--mmio",
        "lenient",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stderr(&output).contains("scenario passed"));
    assert_lenient_warning(&output);
}

#[cfg(feature = "scenario")]
#[test]
fn scenario_report_error_after_execution_still_prints_warning_once() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-scenario-error");
    let elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let scenario = write_scenario(dir.path());
    let report = dir.path().join("missing").join("report.json");
    let output = run(&[
        "run",
        elf.to_str().unwrap(),
        "--scenario",
        scenario.to_str().unwrap(),
        "--scenario-report",
        report.to_str().unwrap(),
        "--mmio",
        "lenient",
    ]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("error:"), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(report.to_str().unwrap()),
        "{}",
        stderr(&output)
    );
    assert_lenient_warning(&output);
}

#[test]
fn arduino_uno_accepts_lenient_mmio_as_a_no_op() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-avr");
    let firmware = dir.join("loop.hex");
    std::fs::write(&firmware, ":02000000FFCF30\n:00000001FF\n").unwrap();
    let output = run(&[
        "run",
        firmware.to_str().unwrap(),
        "--board",
        "arduino-uno",
        "--steps",
        "1",
        "--mmio",
        "lenient",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        !stderr(&output).contains("lenient MMIO"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn arduino_uno_strict_state_accepts_lenient_host_policy() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-avr-state");
    let firmware = dir.join("loop.hex");
    std::fs::write(&firmware, ":02000000FFCF30\n:00000001FF\n").unwrap();
    let state = dir.join("uno.state");
    let saved = run(&[
        "run",
        firmware.to_str().unwrap(),
        "--board",
        "arduino-uno",
        "--steps",
        "1",
        "--save-state",
        state.to_str().unwrap(),
    ]);
    assert!(saved.status.success(), "{}", stderr(&saved));
    let resumed = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--mmio",
        "lenient",
        "--steps",
        "2",
    ]);
    assert!(resumed.status.success(), "{}", stderr(&resumed));
}

#[test]
fn invalid_mmio_value_is_a_usage_error() {
    let output = run(&["run", "missing.elf", "--mmio", "ignore"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let stderr = stderr(&output);
    assert!(
        stderr.contains("strict") && stderr.contains("lenient"),
        "{stderr}"
    );
}

#[test]
fn invalid_op_limit_value_is_a_usage_error() {
    let output = run(&["run", "--op-limits", "lenient"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("strict") && stderr(&output).contains("warn"));
}

#[test]
fn op_limit_warn_is_rejected_on_rp2040() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-op-limits-rp2040");
    let path = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let output = run(&[
        "run",
        path.to_str().unwrap(),
        "--board",
        "pico",
        "--op-limits",
        "warn",
    ]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("does not provide operating-limit checks"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn state_file_restores_mmio_policy_and_warning_history() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-state");
    let elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let state = dir.path().join("loop.state");
    let saved = run(&[
        "run",
        elf.to_str().unwrap(),
        "--mmio",
        "lenient",
        "--steps",
        "2",
        "--save-state",
        state.to_str().unwrap(),
    ]);
    assert!(saved.status.success(), "{}", stderr(&saved));
    let resumed = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--steps",
        "2",
    ]);
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert_lenient_warning(&resumed);
    let agreeing = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--mmio",
        "lenient",
        "--steps",
        "2",
    ]);
    assert!(agreeing.status.success(), "{}", stderr(&agreeing));
    let disagreeing = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--mmio",
        "strict",
        "--steps",
        "2",
    ]);
    assert!(!disagreeing.status.success());
    assert!(
        stderr(&disagreeing).contains("strict") && stderr(&disagreeing).contains("lenient"),
        "{}",
        stderr(&disagreeing)
    );
}

#[test]
fn strict_state_rejects_explicit_lenient_policy() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-strict-state");
    let elf = write_firmware(dir.path(), "loop.elf", Firmware::Loop);
    let state = dir.path().join("loop.state");
    let saved = run(&[
        "run",
        elf.to_str().unwrap(),
        "--steps",
        "1",
        "--save-state",
        state.to_str().unwrap(),
    ]);
    assert!(saved.status.success(), "{}", stderr(&saved));
    let resumed = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--mmio",
        "lenient",
        "--steps",
        "1",
    ]);
    assert!(!resumed.status.success());
    assert!(
        stderr(&resumed).contains("strict") && stderr(&resumed).contains("lenient"),
        "{}",
        stderr(&resumed)
    );
}

#[test]
fn stm32_reserved_rtc_and_crc_registers_halt_even_in_lenient_mode() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-mmio-backup");
    let path = dir.join("reserved.elf");
    for (address, reason) in [
        (0x4000_28a0, "RTC reserved register"),
        (0x4002_3010, "CRC reserved register"),
    ] {
        // Enable CRC on AHB1, then read just past the F411 register bank.
        let image = arm_elf_image(
            NUCLEO_LOAD_ADDR,
            0x2002_0000,
            &[0x4902, 0x4803, 0x6008, 0x4903, 0x6808, 0xe7fe],
            &[0x4002_3830, 1 << 12, address],
        );
        std::fs::write(&path, image).unwrap();
        for policy in ["strict", "lenient"] {
            let args = [
                "run",
                path.to_str().unwrap(),
                "--board",
                "nucleo-f411re",
                "--mmio",
                policy,
            ];
            let check = |extra: &[&str]| {
                let output = run(&[&args[..], extra].concat());
                assert!(!output.status.success(), "{}", stderr(&output));
                assert!(stderr(&output).contains(reason), "{}", stderr(&output));
                assert!(!stderr(&output).contains("lenient MMIO:"));
            };
            check(&["--steps", "10"]);
            #[cfg(feature = "scenario")]
            {
                let script = dir.join("reserved.ts");
                std::fs::write(
                    &script,
                    "export default async function(s) { await s.sleep('1ms'); }",
                )
                .unwrap();
                check(&["--scenario", script.to_str().unwrap()]);
            }
        }
    }
}
