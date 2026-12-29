use std::process::Command;
use std::sync::OnceLock;

use mimop_testkit::firmware::{
    PICO_SDK_HELLO_SERIAL_LINE, PICO_SDK_HELLO_TIMER_PREFIX, SdkElfs, build_pico_sdk_rp2350,
};

static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

fn run_image(image: &[u8], board: &str, timeout: &str, verbose: bool) -> std::process::Output {
    let dir = mimop_testkit::scratch::ScratchDir::new("sdk-cli");
    let path = dir.join("firmware.elf");
    std::fs::write(&path, image).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimop"));
    command.args([
        "run",
        path.to_str().unwrap(),
        "--board",
        board,
        "--timeout",
        &format!("{timeout}tick"),
    ]);
    if verbose {
        command.arg("--verbose");
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{board}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn rp2350_boards_run_sdk_examples() {
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    for board in ["pico2", "xiao-rp2350"] {
        let output = run_image(&fw.hello_serial, board, "225000000", true);
        assert_eq!(
            output.stdout,
            PICO_SDK_HELLO_SERIAL_LINE.repeat(2),
            "{board}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        let leniencies: Vec<_> = stderr
            .lines()
            .filter(|line| line.starts_with("model leniency: "))
            .collect();
        assert_eq!(
            leniencies,
            [
                "model leniency: Secure image runs without TrustZone: TT reports Non-secure, so ROM lookups use NONSEC flags and resolve Secure-only entries",
                "model leniency: RESETS does not gate peripheral register access",
                "model leniency: PLL locks immediately after valid programming and power-up",
            ],
            "{board}: {stderr}"
        );
    }
    let blink = run_image(&fw.blink, "pico2", "60000000", true);
    assert!(blink.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&blink.stderr);
    assert!(
        stderr.contains("GPIO: out=0x00000000  oe=0x02000000"),
        "{stderr}"
    );
    let timer = run_image(&fw.hello_timer, "xiao-rp2350", "60000000", true);
    assert_eq!(timer.stdout, PICO_SDK_HELLO_TIMER_PREFIX);
}

#[test]
fn rp2350_sdk_trace_pc() {
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("sdk-trace");
    let path = dir.join("firmware.elf");
    std::fs::write(&path, &fw.hello_serial).unwrap();
    for board in ["pico2", "xiao-rp2350"] {
        let trace = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args([
                "run",
                path.to_str().unwrap(),
                "--board",
                board,
                "--steps",
                "8",
                "--trace",
            ])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&trace.stderr);
        assert!(trace.status.success(), "{board}: {stderr}");
        assert!(stderr.contains("PC=0x"), "{board}: {stderr}");
    }
}

#[test]
fn pico2_watchdog_example_reboots_without_model_halt() {
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("sdk-watchdog-cli");
    let path = dir.join("hello_watchdog.elf");
    std::fs::write(&path, &fw.hello_watchdog).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            path.to_str().unwrap(),
            "--board",
            "pico2",
            "--timeout",
            "24000000tick",
            "--verbose",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("HALTED: core0 cpu error: Breakpoint { imm8: 0 }")
    );
    assert!(output.stdout.starts_with(b"Clean boot\r\n"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Rebooted by Watchdog!"));
}
