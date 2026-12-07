use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(args)
        .output()
        .unwrap()
}

fn firmware(path: &Path) {
    // LDR UART0_DR; MOVS 'A'; STR; B to MOVS.
    let mut code = vec![0x02, 0x49, 0x41, 0x20, 0x08, 0x60, 0xfc, 0xe7, 0, 0, 0, 0];
    code.extend_from_slice(&0x4003_4000u32.to_le_bytes());
    std::fs::write(path, code).unwrap();
}

#[test]
fn save_then_resume_matches_uninterrupted_uart_and_registers() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-state-continuation");
    let fw = dir.path().join("uart.bin");
    let middle = dir.path().join("middle.state");
    let final_state = dir.path().join("final.state");
    let reference_state = dir.path().join("reference.state");
    firmware(&fw);
    let fw = fw.to_str().unwrap();
    let middle = middle.to_str().unwrap();
    let final_state = final_state.to_str().unwrap();
    let reference_state = reference_state.to_str().unwrap();
    let first = run(&[
        "run",
        fw,
        "--load-addr",
        "0x20000100",
        "--save-state",
        middle,
        "--save-state-at",
        "60",
        "--timeout",
        "160",
        "--verbose",
        "--trace",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(String::from_utf8_lossy(&first.stderr).contains("state saved at tick"));
    let second = run(&[
        "run",
        "--load-state",
        middle,
        "--save-state",
        final_state,
        "--timeout",
        "160",
        "--verbose",
        "--trace",
    ]);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let full = run(&[
        "run",
        fw,
        "--load-addr",
        "0x20000100",
        "--save-state",
        reference_state,
        "--timeout",
        "160",
        "--verbose",
        "--trace",
    ]);
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    assert!(!full.stdout.is_empty());
    let mut combined = first.stdout;
    combined.extend(second.stdout);
    assert_eq!(
        combined,
        full.stdout,
        "first: {}\nsecond: {}\nfull: {}",
        String::from_utf8_lossy(&first.stderr),
        String::from_utf8_lossy(&second.stderr),
        String::from_utf8_lossy(&full.stderr)
    );
    assert_eq!(
        std::fs::read(final_state).unwrap(),
        std::fs::read(reference_state).unwrap()
    );
    let resumed_summary = String::from_utf8_lossy(&second.stderr);
    let full_summary = String::from_utf8_lossy(&full.stderr);
    let registers = |summary: &str| {
        summary
            .split("--- Final State ---")
            .nth(1)
            .unwrap()
            .split("GPIO:")
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(registers(&resumed_summary), registers(&full_summary));
}

#[test]
fn state_option_errors_are_clear() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-state-errors");
    let fw = dir.path().join("loop.bin");
    let state = dir.path().join("state.bin");
    firmware(&fw);
    let fw = fw.to_str().unwrap();
    let state = state.to_str().unwrap();
    let saved = run(&[
        "run",
        fw,
        "--load-addr",
        "0x20000100",
        "--steps",
        "5",
        "--save-state",
        state,
    ]);
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    for (args, text) in [
        (
            vec!["run", "--load-state", state, "--board", "xiao-rp2040"],
            "state file was saved for board",
        ),
        (
            vec!["run", "--load-state", state, "--timeout", "0"],
            "earlier than restored tick",
        ),
        (
            vec![
                "run",
                fw,
                "--load-addr",
                "0x20000100",
                "--timeout",
                "20",
                "--save-state",
                "unreached.state",
                "--save-state-at",
                "100",
            ],
            "--save-state-at 100 was not reached",
        ),
        (
            vec!["run", "--load-state", state, "--input", "missing.toml"],
            "cannot be combined with --input",
        ),
        (
            vec!["run", "--load-state", state, "--stepping", "B0"],
            "the state file fixes the chip variant",
        ),
        (
            vec!["run", "--load-state", state, "--board", "pico2"],
            "state file was saved for board",
        ),
    ] {
        let result = run(&args);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(text),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let both = run(&["run", fw, "--load-state", state]);
    assert!(!both.status.success());
    assert!(String::from_utf8_lossy(&both.stderr).contains("cannot be used with"));
    for (flag, value) in [
        ("--stimulus", Some("missing.vcd")),
        ("--record-input", Some("record.toml")),
        ("--circuit", Some("missing.json")),
        ("--gdb", Some("1234")),
        ("--bmp", Some("1234")),
        ("--rtt", None),
        ("--vcd", Some("output.vcd")),
    ] {
        let mut args = vec!["run", "--load-state", state, flag];
        if let Some(value) = value {
            args.push(value);
        }
        let result = run(&args);
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains(&format!("cannot be combined with {flag}")),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    #[cfg(feature = "scenario")]
    {
        let result = run(&["run", "--load-state", state, "--scenario", "missing.ts"]);
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("cannot be combined with --scenario")
        );
    }
}

#[test]
fn arduino_uno_save_resume_matches_uninterrupted() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-state-avr");
    let fw = dir.path().join("uart.bin");
    let middle = dir.path().join("middle.state");
    let final_state = dir.path().join("final.state");
    let reference_state = dir.path().join("reference.state");
    let words = [0xe008u16, 0x9300, 0x00c1, 0xe408, 0x9300, 0x00c6, 0xcffc];
    std::fs::write(
        &fw,
        words
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let fw = fw.to_str().unwrap();
    let middle = middle.to_str().unwrap();
    let final_state = final_state.to_str().unwrap();
    let reference_state = reference_state.to_str().unwrap();
    let first = run(&[
        "run",
        fw,
        "--board",
        "arduino-uno",
        "--save-state",
        middle,
        "--save-state-at",
        "50",
        "--timeout",
        "150",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let resumed = run(&[
        "run",
        "--board",
        "arduino-uno",
        "--load-state",
        middle,
        "--save-state",
        final_state,
        "--timeout",
        "150",
    ]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let reference = run(&[
        "run",
        fw,
        "--board",
        "arduino-uno",
        "--save-state",
        reference_state,
        "--timeout",
        "150",
    ]);
    assert!(
        reference.status.success(),
        "{}",
        String::from_utf8_lossy(&reference.stderr)
    );
    let mut output = first.stdout;
    output.extend(resumed.stdout);
    assert_eq!(output, reference.stdout);
    assert_eq!(
        std::fs::read(final_state).unwrap(),
        std::fs::read(reference_state).unwrap()
    );
}

fn pico2_elf(path: &Path) {
    let mut elf = vec![0u8; 0x100];
    elf[0..4].copy_from_slice(b"\x7fELF");
    elf[4] = 1; // ELF32
    elf[5] = 1; // little endian
    elf[6] = 1; // ELF version
    elf[16..18].copy_from_slice(&2u16.to_le_bytes()); // executable
    elf[18..20].copy_from_slice(&40u16.to_le_bytes()); // ARM
    elf[20..24].copy_from_slice(&1u32.to_le_bytes());
    elf[24..28].copy_from_slice(&0x2000_0109u32.to_le_bytes());
    elf[28..32].copy_from_slice(&52u32.to_le_bytes());
    elf[40..42].copy_from_slice(&52u16.to_le_bytes());
    elf[42..44].copy_from_slice(&32u16.to_le_bytes());
    elf[44..46].copy_from_slice(&1u16.to_le_bytes());
    elf[52..56].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    elf[56..60].copy_from_slice(&0x100u32.to_le_bytes());
    elf[60..64].copy_from_slice(&0x2000_0100u32.to_le_bytes());
    elf[64..68].copy_from_slice(&0x2000_0100u32.to_le_bytes());
    elf[68..72].copy_from_slice(&10u32.to_le_bytes());
    elf[72..76].copy_from_slice(&10u32.to_le_bytes());
    elf[76..80].copy_from_slice(&7u32.to_le_bytes());
    elf[80..84].copy_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(&0x2008_0000u32.to_le_bytes());
    elf.extend_from_slice(&0x2000_0109u32.to_le_bytes());
    elf.extend_from_slice(&0xe7feu16.to_le_bytes()); // B .
    std::fs::write(path, elf).unwrap();
}

#[test]
fn pico2_save_resume_matches_uninterrupted() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-state-pico2");
    let fw = dir.path().join("loop.elf");
    let mid = dir.path().join("mid.state");
    let end = dir.path().join("end.state");
    let reference = dir.path().join("reference.state");
    pico2_elf(&fw);
    let fw = fw.to_str().unwrap();
    let mid = mid.to_str().unwrap();
    let end = end.to_str().unwrap();
    let reference = reference.to_str().unwrap();
    let first = run(&[
        "run",
        fw,
        "--board",
        "pico2",
        "--save-state",
        mid,
        "--save-state-at",
        "60",
        "--timeout",
        "160",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let second = run(&[
        "run",
        "--load-state",
        mid,
        "--board",
        "pico2",
        "--save-state",
        end,
        "--timeout",
        "160",
    ]);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let full = run(&[
        "run",
        fw,
        "--board",
        "pico2",
        "--save-state",
        reference,
        "--timeout",
        "160",
    ]);
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    assert_eq!(
        std::fs::read(end).unwrap(),
        std::fs::read(reference).unwrap()
    );
    let wrong_board = run(&["run", "--load-state", mid, "--board", "xiao-rp2350"]);
    assert!(!wrong_board.status.success());
    assert!(
        String::from_utf8_lossy(&wrong_board.stderr).contains("state file was saved for board")
    );
}
