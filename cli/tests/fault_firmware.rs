use std::path::Path;
use std::process::{Command, Output};

fn run(elf: &Path, board: &str, script: &Path, timeout: &str, record: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimop"));
    command.args([
        "run",
        elf.to_str().unwrap(),
        "--board",
        board,
        "--input",
        script.to_str().unwrap(),
        "--timeout",
        &format!("{timeout}tick"),
    ]);
    if let Some(path) = record {
        command.args(["--record-input", path.to_str().unwrap()]);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn pico_crc_protocol_distinguishes_line_errors_from_corruption_and_replays() {
    let Some(firmware) =
        mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "crc_uart_link")
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("crc-uart-fault");
    let elf = dir.path().join("crc_uart_link.elf");
    let input = dir.path().join("input.toml");
    let record = dir.path().join("record.toml");
    std::fs::write(&elf, firmware).unwrap();
    let mut script = String::from("version = 1\n");
    for (index, byte) in [1, 65, 213, 1, 66, 220, 1, 67, 220, 1, 0, 21]
        .into_iter()
        .enumerate()
    {
        let tick = 2_000 + index as u64 * 20_000;
        if index == 4 {
            script.push_str(&format!("[[event]]\ntick = {tick}\nfault = 'uart-rx-error'\nuart = 0\nerror = 'framing'\nbytes = [{byte}]\n"));
        } else if index == 10 {
            script.push_str(&format!(
                "[[event]]\ntick = {tick}\nfault = 'uart-rx-error'\nuart = 0\nerror = 'break'\n"
            ));
        } else {
            script.push_str(&format!(
                "[[event]]\ntick = {tick}\nuart = 0\nbytes = [{byte}]\n"
            ));
        }
    }
    std::fs::write(&input, script).unwrap();
    let first = run(&elf, "pico", &input, "600000", Some(&record));
    assert_eq!(first.stdout, b"ready\nACK 1\nNAK line\nNAK crc\nNAK line\n");
    let replay = run(&elf, "pico", &record, "600000", None);
    assert_eq!(first.stdout, replay.stdout);
}

#[test]
fn uno_watchdog_recovers_guard_corruption_after_its_period_and_replays() {
    let Some(firmware) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "wdt_hang_recover")
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("avr-wdt-guard");
    let elf = dir.path().join("wdt_hang_recover.elf");
    let input = dir.path().join("input.toml");
    let record = dir.path().join("record.toml");
    std::fs::write(&elf, firmware).unwrap();
    std::fs::write(
        &input,
        "version = 1\n[[event]]\ntick = 10000\nfault = 'sram-xor'\naddr = 640\nxor = 1\n",
    )
    .unwrap();
    let early = run(&elf, "arduino-uno", &input, "265000", None);
    assert_eq!(early.stdout, b"boot\nrunning\n");
    let first = run(&elf, "arduino-uno", &input, "1340000", Some(&record));
    assert_eq!(first.stdout, b"boot\nrunning\nwdt reset\nrunning\n");
    let replay = run(&elf, "arduino-uno", &record, "1340000", None);
    assert_eq!(first.stdout, replay.stdout);
}
