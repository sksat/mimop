use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .unwrap()
}

fn fixture_from(name: &str) -> Option<(mimop_testkit::scratch::ScratchDir, PathBuf)> {
    if ["arm-none-eabi-as", "arm-none-eabi-ld"]
        .iter()
        .any(|tool| Command::new(tool).arg("--version").output().is_err())
    {
        mimop_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return None;
    }
    let dir = mimop_testkit::scratch::ScratchDir::new(&format!("cli-coverage-{name}"));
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

fn fixture() -> Option<(mimop_testkit::scratch::ScratchDir, PathBuf)> {
    fixture_from("coverage_loop")
}

#[test]
fn entry_loop_counts_one_function_entry() {
    let Some((_firmware_dir, fw)) = fixture_from("coverage_entry_loop") else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-entry-loop");
    let lcov = dir.join("entry.lcov");
    let coverage = dir.join("entry.json");
    let out = run(&[
        "run",
        fw.to_str().unwrap(),
        "--steps",
        "9",
        "--coverage",
        lcov.to_str().unwrap(),
        "--coverage-json",
        coverage.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let trace = std::fs::read_to_string(lcov).unwrap();
    assert!(trace.contains("FNDA:1,loop_fn"), "{trace}");
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(coverage).unwrap()).unwrap();
    let function = value["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "loop_fn")
        .unwrap();
    assert_eq!(function["entries"], 1);
    let start = function["start"].as_u64().unwrap();
    assert_eq!(
        value["instructions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["addr"] == start)
            .unwrap()["count"],
        3
    );
}

#[test]
fn pico_branch_call_graph_has_exact_counts_and_weights() {
    let Some((_firmware_dir, fw)) = fixture_from("coverage_branch_call") else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-branch-call");
    let lcov = dir.join("branch.lcov");
    let folded = dir.join("branch.folded");
    let profile = dir.join("branch.profile.json");
    let out = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        "pico",
        "--steps",
        "34",
        "--coverage",
        lcov.to_str().unwrap(),
        "--profile-folded",
        folded.to_str().unwrap(),
        "--profile-json",
        profile.to_str().unwrap(),
        "--profile-top",
        "2",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lcov = std::fs::read_to_string(lcov).unwrap();
    let lines: Vec<_> = lcov
        .lines()
        .filter(|line| line.starts_with("DA:") || line.starts_with("FNDA:"))
        .collect();
    assert_eq!(
        lines,
        [
            "FNDA:1,reset_handler",
            "FNDA:4,classify",
            "DA:10,1",
            "DA:11,1",
            "DA:13,4",
            "DA:14,4",
            "DA:15,4",
            "DA:16,0",
            "DA:22,4",
            "DA:23,4",
            "DA:24,4",
            "DA:25,2",
            "DA:26,2",
            "DA:28,2",
            "DA:29,2",
        ]
    );
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    assert_eq!(
        value["cores"][0]["functions"],
        serde_json::json!([
            {"name":"classify","self_ticks":20,"inclusive_ticks":20,"retired":20},
            {"name":"reset_handler","self_ticks":14,"inclusive_ticks":34,"retired":14},
        ])
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "core0 (total 34 ticks)\nrank  self ticks  self %  inclusive ticks  inclusive %  retired  name\n   1          20   58.82%               20        58.82%       20  classify\n   2          14   41.18%               34       100.00%       14  reset_handler\n"
    );
    assert_eq!(
        std::fs::read_to_string(folded).unwrap(),
        "core0;reset_handler 14\ncore0;reset_handler;classify 20\n"
    );
}

#[test]
fn avr_branch_call_graph_has_exact_counts_and_weights() {
    let Some(firmware) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "coverage_branch_call")
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-avr-branch-call");
    let elf = dir.join("branch.elf");
    let coverage = dir.join("branch.json");
    let folded = dir.join("branch.folded");
    let profile = dir.join("branch.profile.json");
    std::fs::write(&elf, firmware).unwrap();
    let out = run(&[
        "run",
        elf.to_str().unwrap(),
        "--board",
        "arduino-uno",
        "--steps",
        "40",
        "--coverage-json",
        coverage.to_str().unwrap(),
        "--profile-folded",
        folded.to_str().unwrap(),
        "--profile-json",
        profile.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let hits: serde_json::Value =
        serde_json::from_slice(&std::fs::read(coverage).unwrap()).unwrap();
    let actual: Vec<_> = hits["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["addr"].as_u64().unwrap(),
                row["count"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        actual,
        [
            (0, 1),
            (2, 1),
            (4, 1),
            (6, 1),
            (8, 1),
            (10, 1),
            (12, 4),
            (14, 4),
            (16, 4),
            (20, 4),
            (22, 4),
            (24, 4),
            (26, 2),
            (28, 2),
            (30, 2),
            (32, 2),
            (34, 2),
        ]
    );
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    assert_eq!(
        value["cores"][0]["functions"],
        serde_json::json!([
            {"name":"classify","self_ticks":36,"inclusive_ticks":36,"retired":22},
            {"name":"__ctors_end","self_ticks":29,"inclusive_ticks":65,"retired":18},
        ])
    );
    assert_eq!(
        std::fs::read_to_string(folded).unwrap(),
        "core0;ctors_end 29\ncore0;ctors_end;classify 36\n"
    );
}

#[test]
fn pico_outputs_are_exact_and_repeatable() {
    let Some((_firmware_dir, fw)) = fixture() else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-output");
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
            "100tick",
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-equivalence");
    let coverage = dir.join("coverage.json");
    let vcd = dir.join("coverage.vcd");
    let plain = run(&[
        "check",
        fw.to_str().unwrap(),
        "--timeout",
        "100tick",
        "--assert",
        "r0 > 0",
        "--verbose",
    ]);
    let observed = run(&[
        "check",
        fw.to_str().unwrap(),
        "--timeout",
        "100tick",
        "--assert",
        "r0 > 0",
        "--coverage-json",
        coverage.to_str().unwrap(),
        "--profile-top",
        "1",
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
    assert!(String::from_utf8_lossy(&observed.stderr).contains("rank  self ticks  self %"));
    let plain_run = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "100tick",
        "--verbose",
    ]);
    let observed_run = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "100tick",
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-uart-equivalence");
    let coverage = dir.join("coverage.json");
    let plain = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "200000tick",
        "--verbose",
    ]);
    let observed = run(&[
        "run",
        fw.to_str().unwrap(),
        "--timeout",
        "200000tick",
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-errors");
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
        vec!["check", raw.to_str().unwrap(), "--profile-top", "3"],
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
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-no-dwarf");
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
            mimop_testkit::firmware::build_avr_asm as fn(&str, &str) -> Option<Vec<u8>>,
            "uart_hello",
            "done",
        ),
        (
            "pico2",
            mimop_testkit::firmware::build_m33_asm,
            "uart_hi",
            "reset_handler",
        ),
        (
            "nucleo-f411re",
            mimop_testkit::firmware::build_m4_asm,
            "hello",
            "reset",
        ),
        (
            "nucleo-g071rb",
            mimop_testkit::firmware::build_m0plus_asm,
            "hello",
            "reset",
        ),
        (
            "nucleo-l476rg",
            mimop_testkit::firmware::build_l476_asm,
            "hello",
            "reset",
        ),
        (
            "nucleo-h743zi2",
            mimop_testkit::firmware::build_h743_asm,
            "hello",
            "reset",
        ),
        (
            "nucleo-h753zi",
            mimop_testkit::firmware::build_h753_asm,
            "hello",
            "reset",
        ),
    ];
    for (board, build, name, symbol) in cases {
        let Some(firmware) = build(root, name) else {
            continue;
        };
        let dir = mimop_testkit::scratch::ScratchDir::new(&format!("cli-coverage-{board}"));
        let elf = dir.join("firmware.elf");
        std::fs::write(&elf, firmware).unwrap();
        let mut previous = None;
        for index in 0..2 {
            let coverage = dir.join(format!("coverage-{index}.json"));
            let folded = dir.join(format!("profile-{index}.folded"));
            let out = run(&[
                "run",
                elf.to_str().unwrap(),
                "--board",
                board,
                "--timeout",
                "20000tick",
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
            let coverage = std::fs::read(coverage).unwrap();
            let folded = std::fs::read(folded).unwrap();
            let value: serde_json::Value = serde_json::from_slice(&coverage).unwrap();
            assert!(
                !value["instructions"].as_array().unwrap().is_empty(),
                "{board}"
            );
            assert!(String::from_utf8_lossy(&folded).contains(symbol), "{board}");
            if let Some(first) = &previous {
                assert_eq!(&(coverage.clone(), folded.clone()), first, "{board}");
            }
            previous = Some((coverage, folded));
        }
    }
}

#[test]
fn timer_irq_profile_contains_exception_and_handler() {
    let Some(firmware) =
        mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "timer_irq")
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-timer-irq");
    let elf = dir.join("timer_irq.elf");
    let folded = dir.join("timer_irq.folded");
    std::fs::write(&elf, firmware).unwrap();
    let out = run(&[
        "run",
        elf.to_str().unwrap(),
        "--board",
        "pico",
        "--timeout",
        "2000tick",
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

#[test]
fn repeated_irq_unwinds_to_thread_without_stack_growth() {
    let Some((_firmware_dir, fw)) = fixture_from("coverage_repeat_irq") else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-repeat-irq");
    let folded = dir.join("repeat.folded");
    let profile = dir.join("repeat.profile.json");
    let out = run(&[
        "run",
        fw.to_str().unwrap(),
        "--board",
        "pico",
        "--steps",
        "2000",
        "--profile-folded",
        folded.to_str().unwrap(),
        "--profile-json",
        profile.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stacks = std::fs::read_to_string(folded).unwrap();
    assert!(
        stacks.contains("[exception_15];systick_handler"),
        "{stacks}"
    );
    assert!(stacks.contains("thread_only"), "{stacks}");
    assert!(!stacks.contains("[truncated]"), "{stacks}");
    assert!(
        stacks
            .lines()
            .all(|line| line.split(' ').next().unwrap().split(';').count() <= 6),
        "{stacks}"
    );
    let handler_ticks: u64 = stacks
        .lines()
        .filter(|line| line.contains("[exception_15]"))
        .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
        .sum();
    assert!(handler_ticks > 100, "{stacks}");
    assert!(
        !stacks
            .lines()
            .any(|line| line.contains("[exception_15];thread_only")),
        "{stacks}"
    );
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    let total: u64 = stacks
        .lines()
        .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
        .sum();
    assert_eq!(total, value["cores"][0]["total_ticks"].as_u64().unwrap());
    assert_eq!(
        total,
        value["end_tick"].as_u64().unwrap() - value["cores"][0]["first_tick"].as_u64().unwrap()
    );
}

#[test]
fn pico_dual_core_profiles_distinct_core1_function() {
    let Some(firmware) =
        mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "multicore_simple")
    else {
        return;
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-coverage-dual-core");
    let elf = dir.join("dual.elf");
    let folded = dir.join("dual.folded");
    let profile = dir.join("dual.profile.json");
    std::fs::write(&elf, firmware).unwrap();
    let out = run(&[
        "run",
        elf.to_str().unwrap(),
        "--board",
        "pico",
        "--steps",
        "200",
        "--profile-folded",
        folded.to_str().unwrap(),
        "--profile-json",
        profile.to_str().unwrap(),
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
            .any(|line| line.starts_with("core1;core1_main ")),
        "{stacks}"
    );
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    let end = value["end_tick"].as_u64().unwrap();
    assert_eq!(end, 200);
    assert_eq!(
        value["cores"][0]["functions"],
        serde_json::json!([
            {"name": "core0_main", "self_ticks": 200, "inclusive_ticks": 200, "retired": 200},
        ])
    );
    assert_eq!(
        value["cores"][1]["functions"],
        serde_json::json!([
            {"name": "core1_main", "self_ticks": 181, "inclusive_ticks": 182, "retired": 181},
        ])
    );
    assert_eq!(value["cores"][0]["total_ticks"], 200);
    assert_eq!(value["cores"][1]["total_ticks"], 182);
    assert_eq!(value["cores"][1]["idle_ticks"], 1);
    for core in 0..2 {
        let data = &value["cores"][core];
        let total: u64 = stacks
            .lines()
            .filter(|line| line.starts_with(&format!("core{core};")))
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<u64>().unwrap())
            .sum();
        assert_eq!(total, data["total_ticks"].as_u64().unwrap());
        assert_eq!(total, end - data["first_tick"].as_u64().unwrap());
    }
}
