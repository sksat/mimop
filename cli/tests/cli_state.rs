use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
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
fn unknown_board_mcu_lists_choices_and_file() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-board-mcu");
    let path = dir.path().join("unknown.toml");
    let src = include_str!("../../examples/custom-board/board.toml").replace("atmega328p", "typo");
    std::fs::write(&path, src).unwrap();
    let output = run(&["run", "fw.elf", "--board", path.to_str().unwrap()]);
    assert!(!output.status.success());
    let err = String::from_utf8_lossy(&output.stderr);
    for word in [
        "unknown.toml",
        "identity.mcu",
        "typo",
        "rp2040",
        "rp2350",
        "atmega328p",
    ] {
        assert!(err.contains(word), "{err}");
    }
}

#[test]
fn restore_selects_board_from_header_and_rejects_mismatch() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-board-header");
    let fw = dir.path().join("loop.bin");
    let state = dir.path().join("loop.state");
    firmware(&fw);
    let saved = run(&[
        "run",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000100",
        "--save-state",
        state.to_str().unwrap(),
        "--timeout",
        "60tick",
    ]);
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let resumed = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--timeout",
        "80tick",
    ]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let mismatch = run(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--board",
        "arduino-uno",
    ]);
    let message = String::from_utf8_lossy(&mismatch.stderr);
    assert!(!mismatch.status.success());
    assert!(
        message.contains("arduino-uno") && message.contains("rp-pico"),
        "{message}"
    );
}

#[test]
fn restore_rejects_firmware_only_options() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-options");
    let state = dir.path().join("unused.state");
    for (flag, value) in [
        ("--load-addr", "0x20000000"),
        ("--entry-point", "0x20000000"),
        ("--initial-sp", "0x20001000"),
    ] {
        let output = run(&["run", "--load-state", state.to_str().unwrap(), flag, value]);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("cannot be combined with --load-state")
        );
    }
}

#[test]
fn omitted_timeout_is_relative_to_restored_tick() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-relative-timeout");
    let fw = dir.path().join("loop.bin");
    let middle = dir.path().join("middle.state");
    let implicit = dir.path().join("implicit.state");
    let explicit = dir.path().join("explicit.state");
    firmware(&fw);
    let first = run(&[
        "run",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000100",
        "--save-state",
        middle.to_str().unwrap(),
        "--timeout",
        "60tick",
    ]);
    assert!(first.status.success());
    let first = run(&[
        "run",
        "--load-state",
        middle.to_str().unwrap(),
        "--save-state",
        implicit.to_str().unwrap(),
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let header = mimop::state::peek_state_header(&std::fs::read(&middle).unwrap()).unwrap();
    assert_eq!(
        header.firmware_fingerprint,
        Some(mimop::state::firmware_fingerprint(
            &std::fs::read(&fw).unwrap()
        ))
    );
    let second = run(&[
        "run",
        "--load-state",
        middle.to_str().unwrap(),
        "--save-state",
        explicit.to_str().unwrap(),
        "--timeout",
        "100060tick",
    ]);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(
        std::fs::read(implicit).unwrap(),
        std::fs::read(explicit).unwrap()
    );
}

#[test]
fn restored_default_timeout_overflow_is_reported() {
    use mimop::state::SaveState;
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-overflow");
    let state = dir.path().join("late.state");
    let mut board = mimop_pico::Pico::new();
    board.soc_mut().current_tick = mimop::time::Tick(u64::MAX - 50);
    std::fs::write(&state, board.save_state().unwrap()).unwrap();
    let result = run(&["run", "--load-state", state.to_str().unwrap()]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("overflows u64"));
}

#[test]
fn save_then_resume_matches_uninterrupted_uart_and_registers() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-continuation");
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
        "60tick",
        "--timeout",
        "160tick",
        "--verbose",
        "--trace",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(String::from_utf8_lossy(&first.stderr).contains("state saved at 480 ns (60 tick)"));
    let second = run(&[
        "run",
        "--load-state",
        middle,
        "--save-state",
        final_state,
        "--timeout",
        "160tick",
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
        "160tick",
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-errors");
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
            " disagrees with state file board",
        ),
        (
            vec!["run", "--load-state", state, "--timeout", "0tick"],
            "earlier than restored tick",
        ),
        (
            vec![
                "run",
                fw,
                "--load-addr",
                "0x20000100",
                "--timeout",
                "20tick",
                "--save-state",
                "unreached.state",
                "--save-state-at",
                "100tick",
            ],
            "--save-state-at 100tick was not reached",
        ),
        (
            vec!["run", "--load-state", state, "--input", "missing.toml"],
            "cannot be combined with --input",
        ),
        (
            vec!["run", "--load-state", state, "--revision", "B0"],
            "the state file fixes the chip variant",
        ),
        (
            vec!["run", "--load-state", state, "--board", "pico2"],
            " disagrees with state file board",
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
        ("--press-button", Some("0")),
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-avr");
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
        "50tick",
        "--timeout",
        "150tick",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let resumed = run(&[
        "run",
        "--load-state",
        middle,
        "--save-state",
        final_state,
        "--timeout",
        "150tick",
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
        "150tick",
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

#[test]
fn nucleo_f411re_save_resume_matches_uninterrupted() {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-nucleo");
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../board/nucleo-f411re"),
        "hello",
    ) else {
        mimop_testkit::toolchain::require_toolchain_or_skip("Cortex-M4 toolchain unavailable");
        return;
    };
    let fw = dir.path().join("hello.elf");
    let middle = dir.path().join("middle.state");
    let final_state = dir.path().join("final.state");
    let reference_state = dir.path().join("reference.state");
    std::fs::write(&fw, elf).unwrap();
    let first = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        "nucleo-f411re",
        "--save-state",
        middle.to_str().unwrap(),
        "--timeout",
        "100tick",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let resumed = run(&[
        "run",
        "--load-state",
        middle.to_str().unwrap(),
        "--save-state",
        final_state.to_str().unwrap(),
        "--timeout",
        "1000tick",
    ]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let reference = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        "nucleo-f411re",
        "--save-state",
        reference_state.to_str().unwrap(),
        "--timeout",
        "1000tick",
    ]);
    assert!(
        reference.status.success(),
        "{}",
        String::from_utf8_lossy(&reference.stderr)
    );
    let mut output = first.stdout;
    output.extend(resumed.stdout);
    assert_eq!(output, reference.stdout);
    let resumed_bytes = std::fs::read(final_state).unwrap();
    let reference_bytes = std::fs::read(reference_state).unwrap();
    let lhs = mimop::state::state_payload_bytes(&resumed_bytes).unwrap();
    let rhs = mimop::state::state_payload_bytes(&reference_bytes).unwrap();
    assert!(
        lhs == rhs,
        "saved-state payload differs after Nucleo resume"
    );
}

#[test]
fn nucleo_g071rb_save_resume_matches_uninterrupted() {
    check_nucleo_resume("nucleo-g071rb", mimop_testkit::firmware::build_m0plus_asm);
}

#[test]
fn nucleo_l476rg_save_resume_matches_uninterrupted() {
    check_nucleo_resume("nucleo-l476rg", mimop_testkit::firmware::build_l476_asm);
}

fn check_nucleo_resume(board: &str, build: fn(&str, &str) -> Option<Vec<u8>>) {
    let dir = mimop_testkit::scratch::ScratchDir::new(&format!("cli-state-{board}"));
    let Some(elf) = build(env!("CARGO_MANIFEST_DIR"), "hello") else {
        return;
    };
    let fw = dir.path().join("hello.elf");
    let middle = dir.path().join("middle.state");
    let final_state = dir.path().join("final.state");
    let reference_state = dir.path().join("reference.state");
    std::fs::write(&fw, elf).unwrap();
    let first = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        board,
        "--save-state",
        middle.to_str().unwrap(),
        "--timeout",
        "100tick",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let resumed = run(&[
        "run",
        "--load-state",
        middle.to_str().unwrap(),
        "--save-state",
        final_state.to_str().unwrap(),
        "--timeout",
        "1000tick",
    ]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let reference = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        board,
        "--save-state",
        reference_state.to_str().unwrap(),
        "--timeout",
        "1000tick",
    ]);
    assert!(
        reference.status.success(),
        "{}",
        String::from_utf8_lossy(&reference.stderr)
    );
    let mut output = first.stdout;
    output.extend(resumed.stdout);
    assert_eq!(output, reference.stdout);
    let resumed_bytes = std::fs::read(final_state).unwrap();
    let reference_bytes = std::fs::read(reference_state).unwrap();
    assert_eq!(
        mimop::state::state_payload_bytes(&resumed_bytes).unwrap(),
        mimop::state::state_payload_bytes(&reference_bytes).unwrap()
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-pico2");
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
        "60tick",
        "--timeout",
        "160tick",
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
        "160tick",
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
        "160tick",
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
        String::from_utf8_lossy(&wrong_board.stderr).contains(" disagrees with state file board")
    );
}

#[test]
fn xiao_board_save_resume_matches_uninterrupted() {
    for (board, is_rp2350) in [("xiao-rp2040", false), ("xiao-rp2350", true)] {
        let dir = mimop_testkit::scratch::ScratchDir::new("cli-state-xiao");
        let fw = dir
            .path()
            .join(if is_rp2350 { "loop.elf" } else { "loop.bin" });
        if is_rp2350 {
            pico2_elf(&fw);
        } else {
            firmware(&fw);
        }
        let mid = dir.path().join("mid.state");
        let end = dir.path().join("end.state");
        let reference = dir.path().join("reference.state");
        let mut first = vec!["run", fw.to_str().unwrap(), "--board", board, "--trace"];
        if !is_rp2350 {
            first.extend(["--load-addr", "0x20000100"]);
        }
        first.extend([
            "--save-state",
            mid.to_str().unwrap(),
            "--save-state-at",
            "60tick",
            "--timeout",
            "160tick",
        ]);
        let first = run(&first);
        assert!(
            first.status.success(),
            "{board}: {}",
            String::from_utf8_lossy(&first.stderr)
        );
        let resumed = run(&[
            "run",
            "--load-state",
            mid.to_str().unwrap(),
            "--save-state",
            end.to_str().unwrap(),
            "--trace",
            "--timeout",
            "160tick",
        ]);
        assert!(
            resumed.status.success(),
            "{board}: {}",
            String::from_utf8_lossy(&resumed.stderr)
        );
        let mut full = vec!["run", fw.to_str().unwrap(), "--board", board, "--trace"];
        if !is_rp2350 {
            full.extend(["--load-addr", "0x20000100"]);
        }
        full.extend([
            "--save-state",
            reference.to_str().unwrap(),
            "--timeout",
            "160tick",
        ]);
        let full = run(&full);
        assert!(
            full.status.success(),
            "{board}: {}",
            String::from_utf8_lossy(&full.stderr)
        );
        let mut output = first.stdout;
        output.extend(resumed.stdout);
        assert_eq!(output, full.stdout, "{board}");
        assert_eq!(
            std::fs::read(end).unwrap(),
            std::fs::read(reference).unwrap(),
            "{board}"
        );
    }
}
#[test]
fn explicit_units_and_restored_duration() {
    let gdb = run(&["run", "x", "--gdb", "1234", "--timeout", "15s"]);
    let message = String::from_utf8_lossy(&gdb.stderr);
    assert!(
        message.contains("--gdb") && message.contains("--timeout"),
        "{message}"
    );
    for bad in ["100", "1.5tick", "18446744073709551616tick"] {
        let out = run(&["run", "x", "--timeout", bad]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("200ms") && err.contains("100tick"), "{err}");
    }
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-relative-duration");
    let fw = dir.path().join("loop.bin");
    firmware(&fw);
    let state = dir.path().join("loop.state");
    let path = state.to_str().unwrap();
    let saved = run(&[
        "run",
        "--verbose",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000100",
        "--timeout",
        "1000ticks",
        "--save-state",
        path,
        "--save-state-at",
        "800ns",
    ]);
    let log = String::from_utf8_lossy(&saved.stderr);
    assert!(saved.status.success(), "{log}");
    let tick = |out: &Output| {
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .find_map(|s| s.strip_prefix("Tick: ")?.parse::<u64>().ok())
            .unwrap()
    };
    let start = tick(&saved);
    assert!((100..105).contains(&start));
    for extra in [&[][..], &["--trace"], &["--speed", "1"]] {
        let mut args = vec![
            "run",
            "--verbose",
            "--load-state",
            path,
            "--timeout",
            "1.6us",
        ];
        args.extend(extra);
        let out = run(&args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!((200..205).contains(&(tick(&out) - start)));
    }
}

#[test]
fn rp_screenshot_after_restore() {
    let dir = mimop_testkit::scratch::ScratchDir::new("spi-screen");
    let fw = dir.path().join("fw.elf");
    pico2_elf(&fw);
    let png = dir.path().join("screen.png");
    let state = dir.path().join("display.state");
    let path = png.to_str().unwrap();
    let spec = "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21,width=2,height=3";
    for board in ["pico", "pico2", "xiao-rp2040", "xiao-rp2350"] {
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--board",
            board,
            "--steps",
            "1",
            "--component",
            spec,
            "--save-state",
            state.to_str().unwrap(),
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let out = run(&[
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--steps",
            "1",
            "--screenshot",
            path,
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data = std::fs::read(path).unwrap();
        assert_eq!(&data[16..24], &[0, 0, 0, 2, 0, 0, 0, 3]);
    }
}

#[test]
fn project_raw_firmware_and_implicit_state_conflict() {
    let dir = mimop_testkit::scratch::ScratchDir::new("project-raw");
    firmware(&dir.join("loop.bin"));
    std::fs::write(
        dir.join("mimop.toml"),
        r#"format_version = 1
name = "Loop"
[[boards]]
id = "board"
type = "pico"
firmware = "loop.bin"
load_addr = 0x20000100
revision = "B2"
package = "qfn56"
errata = ["RP2040-E1=off"]
mmio = "strict"
"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(dir.path())
            .args(["run", "--verbose", "--steps", "5"])
            .args(args)
            .output()
            .unwrap()
    };
    let direct = invoke(&[
        "loop.bin",
        "--load-addr",
        "0x20000100",
        "--revision",
        "B2",
        "--errata",
        "RP2040-E1=off",
        "--mmio",
        "strict",
    ]);
    assert!(direct.status.success(), "{direct:?}");
    assert_eq!(invoke(&[]), direct);
    let state = invoke(&["--load-state", "missing.state"]);
    assert!(
        !state.status.success() && String::from_utf8_lossy(&state.stderr).contains("--load-state"),
        "{state:?}"
    );
}

/// RP2040 §2.6.3. The loop repeatedly reads CTR_ACC from SRAM.
#[test]
fn xip_counter_warning_and_saved_exact_mode() {
    let dir = mimop_testkit::scratch::ScratchDir::new("xip-counter-mode");
    let fw = dir.path().join("counter.bin");
    let state = dir.path().join("counter.state");
    let mut code = vec![0x01, 0x49, 0x08, 0x68, 0xfd, 0xe7, 0, 0];
    code.extend_from_slice(&0x1400_0010u32.to_le_bytes());
    std::fs::write(&fw, code).unwrap();
    let mut args = vec![
        "run",
        fw.to_str().unwrap(),
        "--load-addr",
        "0x20000100",
        "--timeout",
        "60tick",
    ];
    let check = |output: Output, warnings| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert_eq!(
            stderr.matches("--xip-cache-exact").count(),
            warnings,
            "{stderr}"
        );
    };
    check(run(&args), 1);
    args.extend(["--xip-cache-exact", "--save-state", state.to_str().unwrap()]);
    check(run(&args), 0);
    check(
        run(&[
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--timeout",
            "120tick",
        ]),
        0,
    );
}
