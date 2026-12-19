use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LOAD_ADDR: u32 = 0x2000_0000;
const NUCLEO_LOAD_ADDR: u32 = 0x0800_0000;
const CODE_OFFSET: u32 = 0x40;
const TBMAN: u32 = 0x4006_c000;
const RP2350_TBMAN: u32 = 0x4016_0000;
// RTC stays unmodelled on every STM32 board, so it probes the MMIO policy.
const RTC: u32 = 0x4000_2800;
const WARNING: &str = "warning: lenient MMIO: unmodelled register 0x4006c000 in TBMAN (0x4006c000) treated as a plain register; first access: read32 at 0x4006c000, tick 1, pc 0x20000042";
const RP2350_WARNING: &str = "warning: lenient MMIO: unmodelled register 0x40160000 in TBMAN (0x40160000) treated as a plain register; first access: read32 at 0x40160000, tick 1, pc 0x20000042";
const NUCLEO_WARNING: &str = "warning: lenient MMIO: unmodelled register 0x40002800 in RTC (0x40002800) treated as a plain register; first access: read32 at 0x40002800, tick 1, pc 0x08000042";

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
        &[RTC],
    )
}

fn stm32_unmodelled_loop_elf() -> Vec<u8> {
    arm_elf_image(
        NUCLEO_LOAD_ADDR,
        0x2000_9000,
        &[0x4901, 0x6808, 0xe7fe, 0x0000],
        &[RTC],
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
    let dir = essiun_testkit::scratch::ScratchDir::new(&format!("cli-mmio-{board}"));
    let path = dir.join("loop.elf");
    std::fs::write(&path, stm32_unmodelled_loop_elf()).unwrap();
    let elf = path.to_str().unwrap();
    let strict = run(&["run", elf, "--board", board, "--steps", "2"]);
    assert!(!strict.status.success(), "{}", stderr(&strict));
    assert!(
        stderr(&strict).contains(&format!("unimplemented {soc} peripheral RTC")),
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

fn arm_elf_image(
    load_addr: u32,
    initial_sp: u32,
    instructions: &[u16],
    literals: &[u32],
) -> Vec<u8> {
    let mut image = vec![0u8; CODE_OFFSET as usize];
    image[0..4].copy_from_slice(&initial_sp.to_le_bytes());
    image[4..8].copy_from_slice(&(load_addr + CODE_OFFSET + 1).to_le_bytes());
    for instruction in instructions {
        image.extend_from_slice(&instruction.to_le_bytes());
    }
    for literal in literals {
        image.extend_from_slice(&literal.to_le_bytes());
    }

    const EHDR: u32 = 52;
    const PHDR: u32 = 32;
    let data_off = EHDR + PHDR;
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    let h16 = |value: u16| value.to_le_bytes();
    let h32 = |value: u32| value.to_le_bytes();
    elf.extend_from_slice(&h16(2));
    elf.extend_from_slice(&h16(40));
    elf.extend_from_slice(&h32(1));
    elf.extend_from_slice(&h32(load_addr + CODE_OFFSET + 1));
    elf.extend_from_slice(&h32(EHDR));
    elf.extend_from_slice(&h32(0));
    elf.extend_from_slice(&h32(0x0500_0200));
    elf.extend_from_slice(&h16(EHDR as u16));
    elf.extend_from_slice(&h16(PHDR as u16));
    elf.extend_from_slice(&h16(1));
    elf.extend_from_slice(&h16(40));
    elf.extend_from_slice(&h16(0));
    elf.extend_from_slice(&h16(0));
    elf.extend_from_slice(&h32(1));
    elf.extend_from_slice(&h32(data_off));
    elf.extend_from_slice(&h32(load_addr));
    elf.extend_from_slice(&h32(load_addr));
    elf.extend_from_slice(&h32(image.len() as u32));
    elf.extend_from_slice(&h32(image.len() as u32));
    elf.extend_from_slice(&h32(7));
    elf.extend_from_slice(&h32(4));
    elf.extend_from_slice(&image);
    elf
}

fn write_firmware(dir: &Path, name: &str, firmware: Firmware) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, arm_elf(firmware)).unwrap();
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(args)
        .output()
        .expect("run essiun")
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-boards");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-rp2350-boards");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-nucleo");
    let path = dir.join("loop.elf");
    std::fs::write(&path, nucleo_loop_elf()).unwrap();
    let elf = path.to_str().unwrap();

    let strict = run(&["run", elf, "--board", "nucleo-f411re", "--steps", "2"]);
    assert_eq!(strict.status.code(), Some(1), "{}", stderr(&strict));
    assert!(
        stderr(&strict).contains("unmodelled silicon address 0x40002800"),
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-outcomes");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-record-error");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-semihost");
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
            "20",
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
            "20",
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
        "20",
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-scenario");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-scenario-error");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-avr");
    let firmware = dir.join("empty.hex");
    std::fs::write(&firmware, ":00000001FF\n").unwrap();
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-avr-state");
    let firmware = dir.join("empty.hex");
    std::fs::write(&firmware, ":00000001FF\n").unwrap();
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-op-limits-rp2040");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-state");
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
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-mmio-strict-state");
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
