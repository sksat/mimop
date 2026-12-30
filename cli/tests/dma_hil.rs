//! dma-cpu 873148b9877ff22b748da2ac612b79099aa008f2 (MIT).
//! With Go, LLVM, CMake, Ninja, Arm GCC and PICO_SDK_PATH configured, run
//! `make firmware HIL_DEV=1 PICO_TOOLS= HIL_BOARD=pico` and repeat for pico2
//! in separate checkouts (generated images.h is board-specific). Set
//! MIMOP_DMA_HIL_PICO and MIMOP_DMA_HIL_PICO2 to the corresponding
//! target/firmware/build-<board>/dma_hil.elf paths. Use a release build.
use mimop_core::{board::BoardSystem, time::Tick};

#[test]
fn pico() {
    run(
        &mut mimop_rp_pico::PicoSystem::new(),
        "MIMOP_DMA_HIL_PICO",
        false,
    );
}
#[test]
fn pico2() {
    run(
        &mut mimop_rp_pico2::Pico2System::new(),
        "MIMOP_DMA_HIL_PICO2",
        true,
    );
}

fn run(board: &mut dyn BoardSystem, var: &str, pico2: bool) {
    let Some(path) = std::env::var_os(var) else {
        eprintln!("skipping without {var}");
        return;
    };
    board.load_elf(&std::fs::read(path).unwrap()).unwrap();
    let mut bytes = Vec::new();
    for n in 1..=10000 {
        board.run_until(Tick(n * 100_003));
        bytes.extend(board.drain_uart_tx(0));
        if board.is_halted() || bytes.windows(14).any(|s| s == b"=== END iter=1") {
            break;
        }
    }
    let text = String::from_utf8(bytes).unwrap();
    eprintln!("{text}");
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert!(text.contains("=== END iter=1"), "{}", board.debug_summary());
    let mut expected = vec![
        "add",
        "logic",
        "condjump_pos",
        "condjump_neg",
        "gpio",
        "perf",
        "irq",
        "poll",
        "cc_arith",
        "cc_control",
        "cc_memory",
        "cc_func",
        "cc_bits",
        "cc_collatz",
        "ccc_memory",
        "ccc_collatz",
    ];
    if pico2 {
        expected.extend(["cc_stdio", "ccc_stdio"]);
    }
    let mut tests = Vec::new();
    let mut cal = Vec::new();
    for line in text.lines() {
        let line = line.split_once("] ").map_or(line, |(_, msg)| msg);
        if let Some(s) = line.strip_prefix("TEST ") {
            let (name, result) = s.split_once(": ").unwrap();
            assert_eq!(result.split_whitespace().next(), Some("PASS"), "{line}");
            tests.push(name);
        }
        if let Some(s) = line.strip_prefix("CAL ") {
            cal.push(s);
        }
    }
    tests.sort_unstable();
    expected.sort_unstable();
    assert_eq!(tests, expected);
    check_cal(&cal, pico2);
}

fn check_cal(lines: &[&str], pico2: bool) {
    assert_eq!(lines.len(), if pico2 { 11 } else { 8 });
    assert_eq!(
        lines[0],
        "trig_while_disabled: busy0=0 busy1=0 dst=0x00 (emu: dst=0)"
    );
    assert_eq!(lines[1], "null_ctrl_trig: irq=1 (emu: 1)");
    assert_eq!(lines[2], "null_count_trig: irq=1 (emu: 1)");
    assert_eq!(
        lines[3],
        "zero_count: busy=0 dst=0x00 irq=1 (emu: busy=0 dst=0 irq=1)"
    );
    let elapsed = lines[4]
        .strip_prefix("idle_credit: elapsed_us=")
        .unwrap()
        .strip_suffix(" (emu: paced, ~300-400)")
        .unwrap()
        .parse::<u32>()
        .unwrap();
    // TIMER0 is programmed for one request per 15000 system clocks.
    let mhz = if pico2 { 150 } else { 125 };
    assert!(
        (300 * 150..=400 * 150).contains(&(elapsed * mhz)),
        "{elapsed}"
    );
    for (line, name) in lines[5..7].iter().zip(["sniff_sum", "sniff_crc32"]) {
        let (got, expected) = line
            .strip_prefix(&format!("{name}: MATCH got="))
            .unwrap()
            .split_once(" emu=")
            .unwrap();
        assert_eq!(got, expected);
    }
    assert_eq!(
        lines[7],
        "compact: MATCH dst0=11223344 dst1=ddccbbaa dst2=11223344 sum=0001000d irq=1 (emu: 11223344 ddccbbaa 11223344 0001000d 1)"
    );
    if pico2 {
        assert_eq!(
            lines[8],
            "flash: machine takes the flash (ARM -> SRAM wait)"
        );
        assert!(lines[9].starts_with("flash: done phase=7 csr=01010801 timer n/EN/after="));
        assert_eq!(
            lines[10],
            "flash: jedec=ef4016 sr=00 wel=02 erased=ffffffff prog=0da0ce11 xip=0da0ce11 -> machine-only flash WORKS"
        );
    }
}
