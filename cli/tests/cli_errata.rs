use std::process::Command;

fn cli(args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .output()
        .unwrap();
    (
        output.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

#[test]
fn listing_shows_applicability_and_provenance() {
    let (status, output) = cli(&["errata", "--board", "pico2", "--revision", "A2"]);
    assert_eq!(status, 0, "{output}");
    assert!(output.contains("RP2350-E2"), "{output}");
    assert!(output.contains("applies"), "{output}");
    assert!(output.contains("source"), "{output}");
}

#[test]
fn invalid_variants_and_overrides_are_cli_errors() {
    let cases = [
        (&["--board", "pico2", "--revision", "B0"][..], "RP2350"),
        (
            &["--board", "arduino-uno", "--revision", "A2"][..],
            "arduino-uno",
        ),
        (&["--board", "pico", "--package", "qfn80"][..], "package"),
        (
            &["--board", "pico2", "--errata", "RP2350-E999=off"][..],
            "unknown erratum",
        ),
        (
            &["--board", "pico2", "--errata", "bad=off"][..],
            "unknown erratum",
        ),
        (
            &[
                "--board",
                "pico2",
                "--errata",
                "RP2350-E2=off",
                "--errata",
                "RP2350-E2=on",
            ][..],
            "duplicate",
        ),
        (
            &["--board", "pico", "--errata", "RP2040-E8=on"][..],
            "not modelled",
        ),
    ];
    for (flags, expected) in cases {
        let mut args = vec!["run", "unused.bin"];
        args.extend_from_slice(flags);
        let (status, output) = cli(&args);
        assert_eq!(status, 2, "{args:?}: {output}");
        assert!(output.contains(expected), "{args:?}: {output}");
    }
}

#[test]
fn test_runner_rejects_variant_mismatch_before_loading_firmware() {
    let (status, output) = cli(&[
        "test-runner",
        "--board",
        "pico2",
        "--revision",
        "B1",
        "missing.elf",
    ]);
    assert_eq!(status, 2, "{output}");
    assert!(output.contains("incompatible"), "{output}");
}

#[test]
fn run_and_check_accept_variant_flags_and_print_resolved_state() {
    let dir = mimop_testkit::scratch::ScratchDir::new("errata");
    let path = dir.join("firmware.bin");
    std::fs::write(&path, 0xe7feu16.to_le_bytes()).unwrap();
    let path = path.to_str().unwrap();
    for command in ["run", "check"] {
        let base = [
            command,
            path,
            "--board",
            "pico",
            "--load-addr",
            "0x20000000",
            "--steps",
            "1",
            "--revision",
            "B0",
            "--package",
            "qfn56",
            "--verbose",
        ];
        let (status, output) = cli(&base);
        assert_eq!(status, 0, "{command}: {output}");
        assert!(output.contains("RP2040-E1 [modelled]"), "{output}");
        let (status, output) = cli(&[
            command,
            path,
            "--board",
            "pico",
            "--load-addr",
            "0x20000000",
            "--steps",
            "1",
            "--revision",
            "B0",
            "--package",
            "qfn56",
            "--errata",
            "RP2040-E1=off,RP2040-E5=off",
            "--verbose",
        ]);
        assert_eq!(status, 0, "{command}: {output}");
        assert!(output.contains("RP2040 B0"), "{output}");
        assert!(output.contains("QFN56"), "{output}");
        assert!(output.contains("active errata"), "{output}");
        assert!(!output.contains("RP2040-E1 [modelled]"), "{output}");
    }
}

fn tiny_rp2350_elf() -> Vec<u8> {
    const BASE: u32 = 0x2000_0000;
    let mut image = vec![0; 0x40];
    image[0..4].copy_from_slice(&0x2008_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&(BASE + 0x41).to_le_bytes());
    image.extend_from_slice(&0x4801u16.to_le_bytes());
    image.extend_from_slice(&0x6800u16.to_le_bytes());
    image.extend_from_slice(&0xe7feu16.to_le_bytes());
    image.extend_from_slice(&0u16.to_le_bytes());
    image.extend_from_slice(&0x4000_0000u32.to_le_bytes());
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    for word in [2u16, 40] {
        elf.extend_from_slice(&word.to_le_bytes());
    }
    for word in [1u32, BASE + 0x41, 52, 0, 0x0500_0200] {
        elf.extend_from_slice(&word.to_le_bytes());
    }
    for word in [52u16, 32, 1, 40, 0, 0] {
        elf.extend_from_slice(&word.to_le_bytes());
    }
    for word in [
        1u32,
        84,
        BASE,
        BASE,
        image.len() as u32,
        image.len() as u32,
        7,
        4,
    ] {
        elf.extend_from_slice(&word.to_le_bytes());
    }
    elf.extend_from_slice(&image);
    elf
}

#[test]
fn stepping_changes_sysinfo_chip_id_in_check() {
    let dir = mimop_testkit::scratch::ScratchDir::new("errata");
    let path = dir.join("firmware.elf");
    std::fs::write(&path, tiny_rp2350_elf()).unwrap();
    let path = path.to_str().unwrap();
    for (stepping, chip_id) in [("A2", "0x20004927"), ("A4", "0x30004927")] {
        let assertion = format!("r0 == {chip_id}");
        let (status, output) = cli(&[
            "check",
            path,
            "--board",
            "pico2",
            "--revision",
            stepping,
            "--steps",
            "2",
            "--assert",
            &assertion,
        ]);
        assert_eq!(status, 0, "{stepping}: {output}");
    }
}

#[test]
fn help_and_listing_use_board_packages() {
    let (_, help) = cli(&["run", "--board", "pico2", "--help"]);
    assert!(
        help.contains("A2, A3, A4") && !help.contains("B0, B1"),
        "{help}"
    );
    let (status, out) = cli(&["errata", "--board", "pico2", "--package", "qfn80"]);
    assert_eq!(status, 2, "{out}");
    assert!(out.contains("QFN60"));
}

#[test]
fn uno_revisions() {
    let (status, text) = cli(&["errata", "--board", "arduino-uno"]);
    assert_eq!(status, 0, "{text}");
    assert!(text.contains("ATMEGA328P D PDIP28"));
    let (status, text) = cli(&["errata", "--board", "arduino-uno", "--revision", "c"]);
    assert_eq!(status, 2);
    assert!(text.contains("never released"));
}

// RP2040 B.1.2 and RP2350 D.2 (reboot) are properties of the loaded image.
#[test]
fn mask_rom_errata_require_matching_rom() {
    for (board, id) in [("pico", "RP2040-E14"), ("pico2", "RP2350-E30")] {
        let (code, out) = cli(&["errata", "--board", board]);
        assert_eq!(code, 0);
        assert!(
            out.lines()
                .any(|line| line.starts_with(id) && line.contains("needs --boot rom-flash"))
        );
        for action in ["on", "off"] {
            let (code, out) = cli(&[
                "run",
                "unused.bin",
                "--board",
                board,
                "--errata",
                &format!("{id}={action}"),
            ]);
            assert_eq!(code, 2);
            assert!(out.contains("mask ROM"), "{out}");
        }
    }
}

/// The page of each MCU lists every registered erratum with its revisions and the state of its model.
#[test]
fn documented_errata_match_the_registries() {
    use mimop::errata::ModelStatus;
    for (chip, registry) in [
        ("ATmega328P", &mimop_atmega328p::errata::REGISTRY),
        ("RP2040", &mimop_rp2040::errata::REGISTRY),
        ("RP2350", &mimop_rp2350::errata::REGISTRY),
    ] {
        let page = format!("../docs/mcu/{}.md", chip.to_lowercase());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(page);
        let text = std::fs::read_to_string(path).unwrap();
        let section = text.split_once("\n## Errata\n").expect(chip).1;
        let section = section.split("\n#").next().unwrap();
        let documented: Vec<[&str; 3]> = section
            .lines()
            .filter_map(|line| line.strip_prefix("| "))
            .skip(1)
            .map(|row| {
                let mut cells = row.split(" | ");
                std::array::from_fn(|_| cells.next().unwrap())
            })
            .collect();
        let prefix = format!("{}-", chip.to_uppercase());
        let registered: Vec<[String; 3]> = registry
            .table
            .iter()
            .map(|e| {
                let mark = match e.model {
                    ModelStatus::Modelled => "✅",
                    ModelStatus::NeedsRom => "ROM",
                    ModelStatus::Partial(_) => "🟡",
                    ModelStatus::NotModelled(_) => "❌",
                };
                [
                    e.id.strip_prefix(&prefix).unwrap().to_owned(),
                    e.affects.revisions.join(", "),
                    mark.to_owned(),
                ]
            })
            .collect();
        assert_eq!(documented, registered, "{chip}");
    }
}
