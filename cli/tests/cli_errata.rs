use std::process::Command;

fn cli(args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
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
    let (status, output) = cli(&["errata", "--board", "pico2", "--stepping", "A2"]);
    assert_eq!(status, 0, "{output}");
    assert!(output.contains("RP2350-E2"), "{output}");
    assert!(output.contains("applies"), "{output}");
    assert!(output.contains("source"), "{output}");
}

#[test]
fn invalid_variants_and_overrides_are_cli_errors() {
    let cases = [
        (&["--board", "pico2", "--stepping", "B0"][..], "RP2040"),
        (
            &["--board", "arduino-uno", "--stepping", "A2"][..],
            "Arduino",
        ),
        (&["--board", "pico", "--package", "qfn80"][..], "package"),
        (
            &["--board", "pico2", "--erratum", "RP2350-E999=off"][..],
            "unknown erratum",
        ),
        (
            &["--board", "pico2", "--erratum", "bad=off"][..],
            "unknown erratum",
        ),
        (
            &[
                "--board",
                "pico2",
                "--erratum",
                "RP2350-E2=off",
                "--erratum",
                "RP2350-E2=on",
            ][..],
            "duplicate",
        ),
        (
            &["--board", "pico", "--erratum", "RP2040-E2=on"][..],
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
        "--stepping",
        "B1",
        "missing.elf",
    ]);
    assert_eq!(status, 2, "{output}");
    assert!(output.contains("incompatible"), "{output}");
}

#[test]
fn run_and_check_accept_variant_flags_and_print_resolved_state() {
    let path = std::env::temp_dir().join(format!("essiun-errata-{}.bin", std::process::id()));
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
            "--chip-rev",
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
            "--stepping",
            "B0",
            "--package",
            "qfn56",
            "--erratum",
            "RP2040-E1=off",
            "--verbose",
        ]);
        assert_eq!(status, 0, "{command}: {output}");
        assert!(output.contains("RP2040 B0"), "{output}");
        assert!(output.contains("QFN56"), "{output}");
        assert!(output.contains("active errata"), "{output}");
        assert!(!output.contains("RP2040-E1 [modelled]"), "{output}");
    }
    std::fs::remove_file(path).unwrap();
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
    let path = std::env::temp_dir().join(format!("essiun-errata-{}.elf", std::process::id()));
    std::fs::write(&path, tiny_rp2350_elf()).unwrap();
    let path = path.to_str().unwrap();
    for (stepping, chip_id) in [("A2", "0x20004927"), ("A4", "0x30004927")] {
        let assertion = format!("r0 == {chip_id}");
        let (status, output) = cli(&[
            "check",
            path,
            "--board",
            "pico2",
            "--stepping",
            stepping,
            "--steps",
            "2",
            "--assert",
            &assertion,
        ]);
        assert_eq!(status, 0, "{stepping}: {output}");
    }
    std::fs::remove_file(path).unwrap();
}
