use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args(args)
        .output()
        .unwrap()
}

fn fixture_from(name: &str) -> Option<(essiun_testkit::scratch::ScratchDir, PathBuf)> {
    if ["arm-none-eabi-as", "arm-none-eabi-ld"]
        .iter()
        .any(|tool| Command::new(tool).arg("--version").output().is_err())
    {
        essiun_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return None;
    }
    let dir = essiun_testkit::scratch::ScratchDir::new(&format!("cli-coverage-{name}"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let obj = dir.join("loop.o");
    let elf = dir.join("loop.elf");
    let assembled = Command::new("arm-none-eabi-as")
        .args(["-g", "-mcpu=cortex-m0plus", "-mthumb"])
        .arg(root.join(format!("tests/fixtures/{name}.s")))
        .arg("-o")
        .arg(&obj)
        .output()
        .unwrap();
    assert!(
        assembled.status.success(),
        "{}",
        String::from_utf8_lossy(&assembled.stderr)
    );
    let linked = Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(root.join("../soc/rp2040/tests/firmware/minimal.ld"))
        .arg(&obj)
        .arg("-o")
        .arg(&elf)
        .output()
        .unwrap();
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    Some((dir, elf))
}

fn fixture() -> Option<(essiun_testkit::scratch::ScratchDir, PathBuf)> {
    fixture_from("coverage_loop")
}

#[test]
fn pico_outputs_are_exact_and_repeatable() {
    let Some((_firmware_dir, fw)) = fixture() else {
        return;
    };
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-coverage-output");
    let mut outputs = Vec::new();
    for index in 0..2 {
        let lcov = dir.join(format!("{index}.lcov"));
        let coverage = dir.join(format!("{index}.json"));
        let folded = dir.join(format!("{index}.folded"));
        let profile = dir.join(format!("{index}.profile.json"));
        let out = run(&[
            "run",
            fw.to_str().unwrap(),
            "--timeout",
            "100",
            "--coverage",
            lcov.to_str().unwrap(),
            "--coverage-json",
            coverage.to_str().unwrap(),
            "--profile-folded",
            folded.to_str().unwrap(),
            "--profile-json",
            profile.to_str().unwrap(),
            "--verbose",
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let files = [&lcov, &coverage, &folded, &profile].map(|path| std::fs::read(path).unwrap());
        let trace = String::from_utf8(files[0].clone()).unwrap();
        assert!(
            trace.contains("SF:")
                && trace.contains("LF:")
                && trace.contains("LH:")
                && trace.contains("end_of_record"),
            "{trace}"
        );
        assert!(trace.contains("FNDA:0,unreached"), "{trace}");
        assert!(
            trace
                .lines()
                .any(|line| line.starts_with("DA:12,") && !line.ends_with(",0")),
            "{trace}"
        );
        assert!(
            trace
                .lines()
                .any(|line| line.starts_with("DA:30,") && line.ends_with(",0")),
            "{trace}"
        );
        let value: serde_json::Value = serde_json::from_slice(&files[1]).unwrap();
        let addresses: Vec<u64> = value["instructions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["addr"].as_u64().unwrap())
            .collect();
        assert_eq!(
            addresses,
            vec![
                0x2000_0008,
                0x2000_000a,
                0x2000_000e,
                0x2000_0010,
                0x2000_0012
            ]
        );
        let folded_text = String::from_utf8(files[2].clone()).unwrap();
        assert!(
            folded_text.contains("core0;reset_handler;callee"),
            "{folded_text}"
        );
        let profile_value: serde_json::Value = serde_json::from_slice(&files[3]).unwrap();
        let total: u64 = folded_text
            .lines()
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
            .sum();
        assert_eq!(
            total,
            profile_value["cores"][0]["total_ticks"].as_u64().unwrap()
        );
        assert_eq!(
            total,
            profile_value["end_tick"].as_u64().unwrap()
                - profile_value["cores"][0]["first_tick"].as_u64().unwrap()
        );
        outputs.push(files);
    }
    assert_eq!(outputs[0], outputs[1]);
}

#[test]
fn observed_and_plain_check_agree() {
    let Some((_dir, fw)) = fixture() else { return };
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-coverage-equivalence");
    let coverage = dir.join("coverage.json");
    let vcd = dir.join("coverage.vcd");
    let plain = run(&[
        "check",
        fw.to_str().unwrap(),
        "--timeout",
        "100",
        "--assert",
        "r0 > 0",
        "--verbose",
    ]);
    let observed = run(&[
        "check",
        fw.to_str().unwrap(),
        "--timeout",
        "100",
        "--assert",
        "r0 > 0",
        "--coverage-json",
        coverage.to_str().unwrap(),
        "--verbose",
    ]);
    assert!(
        plain.status.success(),
        "{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    assert!(
        observed.status.success(),
        "{}",
        String::from_utf8_lossy(&observed.stderr)
    );
    assert_eq!(plain.stdout, observed.stdout);
    let plain_run = run(&["run", fw.to_str().unwrap(), "--timeout", "100", "--verbose"]);
    let observed_run = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "100",
        "--verbose",
        "--coverage-json",
        coverage.to_str().unwrap(),
        "--vcd",
        vcd.to_str().unwrap(),
        "--rtt",
    ]);
    assert!(plain_run.status.success() && observed_run.status.success());
    assert_eq!(plain_run.stdout, observed_run.stdout);
    let tick = |output: &Output| {
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find(|line| line.starts_with("Tick: "))
            .unwrap()
            .to_owned()
    };
    assert_eq!(tick(&plain_run), tick(&observed_run));
    assert!(
        std::fs::read_to_string(vcd)
            .unwrap()
            .contains("$enddefinitions")
    );
    let steps = run(&[
        "run",
        fw.to_str().unwrap(),
        "--steps",
        "20",
        "--coverage-json",
        coverage.to_str().unwrap(),
        "--trace",
    ]);
    assert!(
        steps.status.success(),
        "{}",
        String::from_utf8_lossy(&steps.stderr)
    );
    assert!(String::from_utf8_lossy(&steps.stderr).contains("PC=0x"));
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(coverage).unwrap()).unwrap();
    assert!(!value["instructions"].as_array().unwrap().is_empty());
}

#[test]
fn observed_run_preserves_uart_and_final_tick() {
    let Some((_dir, fw)) = fixture_from("reset_banner") else {
        return;
    };
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-coverage-uart-equivalence");
    let coverage = dir.join("coverage.json");
    let plain = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "200000",
        "--verbose",
    ]);
    let observed = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "200000",
        "--verbose",
        "--coverage-json",
        coverage.to_str().unwrap(),
    ]);
    assert!(
        plain.status.success(),
        "{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    assert!(
        observed.status.success(),
        "{}",
        String::from_utf8_lossy(&observed.stderr)
    );
    assert_eq!(plain.stdout, b"B\n");
    assert_eq!(plain.stdout, observed.stdout);
    let tick = |output: &Output| {
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find(|line| line.starts_with("Tick: "))
            .unwrap()
            .to_owned()
    };
    assert_eq!(tick(&plain), tick(&observed));
}

#[test]
fn incompatible_options_and_raw_binary_are_rejected() {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-coverage-errors");
    let raw = dir.join("raw.bin");
    std::fs::write(&raw, [0xfe, 0xe7]).unwrap();
    let output = dir.join("out.json");
    let cases: Vec<Vec<&str>> = vec![
        vec![
            "run",
            "--load-state",
            "missing.state",
            "--coverage-json",
            output.to_str().unwrap(),
        ],
        vec![
            "run",
            raw.to_str().unwrap(),
            "--load-addr",
            "0x20000000",
            "--coverage-json",
            output.to_str().unwrap(),
        ],
        vec![
            "run",
            raw.to_str().unwrap(),
            "--coverage",
            output.to_str().unwrap(),
            "--gdb",
            "1234",
        ],
        vec![
            "run",
            raw.to_str().unwrap(),
            "--coverage",
            output.to_str().unwrap(),
            "--semihosting",
        ],
    ];
    for args in cases {
        let out = run(&args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("coverage"),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn lcov_without_dwarf_suggests_address_coverage() {
    let Some((_dir, fw)) = fixture() else { return };
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-coverage-no-dwarf");
    let stripped = dir.join("stripped.elf");
    let result = Command::new("arm-none-eabi-objcopy")
        .arg("--strip-debug")
        .arg(&fw)
        .arg(&stripped)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = dir.join("coverage.lcov");
    let failed = run(&[
        "run",
        stripped.to_str().unwrap(),
        "--coverage",
        output.to_str().unwrap(),
    ]);
    assert_eq!(failed.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&failed.stderr).contains("--coverage-json"));
    let succeeded = run(&[
        "run",
        stripped.to_str().unwrap(),
        "--steps",
        "8",
        "--coverage-json",
        output.to_str().unwrap(),
    ]);
    assert!(
        succeeded.status.success(),
        "{}",
        String::from_utf8_lossy(&succeeded.stderr)
    );
}

#[test]
fn other_boards_export_observed_execution() {
    let root = env!("CARGO_MANIFEST_DIR");
    let cases = [
        (
            "arduino-uno",
            essiun_testkit::firmware::build_avr_asm as fn(&str, &str) -> Option<Vec<u8>>,
            "uart_hello",
            "done",
        ),
        (
            "pico2",
            essiun_testkit::firmware::build_m33_asm,
            "uart_hi",
            "reset_handler",
        ),
        (
            "nucleo-f411re",
            essiun_testkit::firmware::build_m4_asm,
            "hello",
            "reset",
        ),
    ];
    for (board, build, name, symbol) in cases {
        let Some(firmware) = build(root, name) else {
            continue;
        };
        let dir = essiun_testkit::scratch::ScratchDir::new(&format!("cli-coverage-{board}"));
        let elf = dir.join("firmware.elf");
        let coverage = dir.join("coverage.json");
        let folded = dir.join("profile.folded");
        std::fs::write(&elf, firmware).unwrap();
        let out = run(&[
            "run",
            elf.to_str().unwrap(),
            "--board",
            board,
            "--timeout",
            "500",
            "--coverage-json",
            coverage.to_str().unwrap(),
            "--profile-folded",
            folded.to_str().unwrap(),
        ]);
        assert!(
            out.status.success(),
            "{board}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(coverage).unwrap()).unwrap();
        assert!(
            !value["instructions"].as_array().unwrap().is_empty(),
            "{board}"
        );
        let stacks = std::fs::read_to_string(folded).unwrap();
        assert!(stacks.contains(symbol), "{board}: {stacks}");
    }
}

#[test]
fn timer_irq_profile_contains_exception_and_handler() {
    let Some(firmware) =
        essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "timer_irq")
    else {
        return;
    };
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-coverage-timer-irq");
    let elf = dir.join("timer_irq.elf");
    let folded = dir.join("timer_irq.folded");
    std::fs::write(&elf, firmware).unwrap();
    let out = run(&[
        "run",
        elf.to_str().unwrap(),
        "--board",
        "pico",
        "--timeout",
        "2000",
        "--profile-folded",
        folded.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stacks = std::fs::read_to_string(folded).unwrap();
    assert!(
        stacks
            .lines()
            .any(|line| line.contains(";[exception_16];timer_irq_handler ")),
        "{stacks}"
    );
}
