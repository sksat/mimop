use std::process::{Command, Output};
use std::sync::OnceLock;

use essiun_testkit::firmware::{PICO_SDK_HELLO_SERIAL_LINE, SdkElfs, build_pico_sdk_rp2040};
use essiun_testkit::scratch::ScratchDir;

static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

fn invoke(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_essiun"))
        .env_remove("ESSIUN_RP2040_BOOTROM")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn rom_flash_state_resumes_without_rom_path() {
    let dir = ScratchDir::new("rom-cli-state");
    let firmware = dir.join("firmware.bin");
    let rom = dir.join("synthetic-rom.bin");
    let mid = dir.join("mid.state");
    let resumed = dir.join("resumed.state");
    let uninterrupted = dir.join("uninterrupted.state");
    std::fs::write(&firmware, [0xfe, 0xe7]).unwrap();
    let mut image = vec![0u8; 16384];
    image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
    image[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
    std::fs::write(&rom, image).unwrap();
    let fw = firmware.to_str().unwrap();
    let rp = rom.to_str().unwrap();
    let middle = mid.to_str().unwrap();
    let resumed_path = resumed.to_str().unwrap();
    let full = uninterrupted.to_str().unwrap();
    let first = invoke(&[
        "run",
        fw,
        "--load-addr",
        "0x10000100",
        "--boot",
        "rom-flash",
        "--bootrom",
        rp,
        "--save-state",
        middle,
        "--save-state-at",
        "10",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let conflict = invoke(&["run", "--load-state", middle, "--boot", "rom-flash"]);
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--load-state"));
    let conflict = invoke(&["run", "--load-state", middle, "--bootrom", rp]);
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--load-state"));
    let resumed_run = invoke(&[
        "run",
        "--load-state",
        middle,
        "--save-state",
        resumed_path,
        "--save-state-at",
        "20",
    ]);
    assert!(
        resumed_run.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed_run.stderr)
    );
    let full_run = invoke(&[
        "run",
        fw,
        "--load-addr",
        "0x10000100",
        "--boot",
        "rom-flash",
        "--bootrom",
        rp,
        "--save-state",
        full,
        "--save-state-at",
        "20",
    ]);
    assert!(
        full_run.status.success(),
        "{}",
        String::from_utf8_lossy(&full_run.stderr)
    );
    assert_eq!(
        std::fs::read(resumed).unwrap(),
        std::fs::read(uninterrupted).unwrap()
    );
}

#[test]
fn boot_flags_and_errors() {
    let dir = ScratchDir::new("rom-cli-errors");
    let firmware = dir.join("firmware.bin");
    let rom = dir.join("wrong-rom.bin");
    std::fs::write(&firmware, [0u8]).unwrap();
    std::fs::write(&rom, [0u8; 4]).unwrap();
    let fw = firmware.to_str().unwrap();
    let rp = rom.to_str().unwrap();
    for subcommand in ["run", "check"] {
        let missing = invoke(&[subcommand, fw, "--boot", "rom-flash"]);
        assert_eq!(missing.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&missing.stderr).contains("ESSIUN_RP2040_BOOTROM"));
        let wrong = invoke(&[subcommand, fw, "--boot", "rom-flash", "--bootrom", rp]);
        assert_eq!(wrong.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&wrong.stderr).contains("wrong size: 4 bytes (expected 16384)")
        );
        let from_env = Command::new(env!("CARGO_BIN_EXE_essiun"))
            .env("ESSIUN_RP2040_BOOTROM", rp)
            .args([
                subcommand,
                fw,
                "--board",
                "xiao-rp2040",
                "--boot",
                "rom-flash",
            ])
            .output()
            .unwrap();
        assert_eq!(from_env.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&from_env.stderr)
                .contains("wrong size: 4 bytes (expected 16384)")
        );
        for board in ["pico2", "xiao-rp2350", "arduino-uno", "nucleo-f411re"] {
            let unsupported = invoke(&[subcommand, fw, "--board", board, "--boot", "rom-flash"]);
            assert_eq!(unsupported.status.code(), Some(2));
            assert!(
                String::from_utf8_lossy(&unsupported.stderr)
                    .contains("not supported for this board")
            );
        }
    }
    let valid = dir.join("unknown-rom.bin");
    let mut image = vec![0u8; 16384];
    image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    image[0x10..0x14].copy_from_slice(b"Mu\x01\x03");
    std::fs::write(&valid, image).unwrap();
    let mismatch = invoke(&[
        "run",
        fw,
        "--board",
        "pico",
        "--stepping",
        "b0",
        "--boot",
        "rom-flash",
        "--bootrom",
        valid.to_str().unwrap(),
        "--steps",
        "1",
    ]);
    assert_eq!(mismatch.status.code(), Some(2));
    let mismatch_error = String::from_utf8_lossy(&mismatch.stderr);
    assert!(mismatch_error.contains("B0"), "{mismatch_error}");
    assert!(mismatch_error.contains("B2"), "{mismatch_error}");
    assert!(mismatch_error.contains("--stepping"), "{mismatch_error}");
    let unknown = invoke(&[
        "run",
        fw,
        "--boot",
        "rom-flash",
        "--bootrom",
        valid.to_str().unwrap(),
        "--load-addr",
        "0x20000000",
        "--steps",
        "1",
        "--verbose",
    ]);
    let stderr = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        stderr.contains("rom-flash requires a flash-range payload"),
        "{stderr}"
    );
    assert!(stderr.contains("RP2040 boot ROM SHA-256:"), "{stderr}");
    assert!(
        stderr.contains("warning: unknown RP2040 boot ROM SHA-256"),
        "{stderr}"
    );
    let invalid = invoke(&["run", fw, "--boot", "unexpected"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid value"));
}

#[test]
fn explicit_direct_preserves_existing_firmware_output() {
    let Some(fw) = essiun_testkit::firmware::build_embassy(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let dir = ScratchDir::new("rom-cli-direct");
    let firmware = dir.join("embassy.elf");
    std::fs::write(&firmware, &fw.hello).unwrap();
    let path = firmware.to_str().unwrap();
    let args = ["run", path, "--board", "pico", "--timeout", "16500000"];
    let baseline = invoke(&args);
    let direct = invoke(&[
        "run",
        path,
        "--board",
        "pico",
        "--timeout",
        "16500000",
        "--boot",
        "direct",
    ]);
    assert_eq!(baseline.status.code(), direct.status.code());
    assert_eq!(baseline.stdout, direct.stdout);
    assert_eq!(baseline.stderr, direct.stderr);
    assert_eq!(baseline.stdout, b"embassy up\r\n");
}

#[test]
fn real_rom_sdk_hello_when_supplied() {
    let Some(rom) = essiun_testkit::bootrom::supplied_rp2040_rom() else {
        return;
    };
    let Some(fw) = FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
    else {
        return;
    };
    let dir = ScratchDir::new("rom-cli-real");
    let firmware = dir.join("hello.elf");
    std::fs::write(&firmware, &fw.hello_serial).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            firmware.to_str().unwrap(),
            "--board",
            "pico",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--timeout",
            "50000000",
            "--verbose",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.starts_with(PICO_SDK_HELLO_SERIAL_LINE));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("RP2040-B2 (pico-bootrom-rp2040 release b2)"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("warning: unknown RP2040 boot ROM"),
        "{stderr}"
    );
    let ram = dir.join("ram.bin");
    std::fs::write(&ram, [0u8; 4]).unwrap();
    let fallback = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .args([
            "run",
            ram.to_str().unwrap(),
            "--board",
            "pico",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--load-addr",
            "0x20000000",
            "--timeout",
            "50000000",
        ])
        .output()
        .unwrap();
    assert_eq!(fallback.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&fallback.stderr)
            .contains("rom-flash requires a flash-range payload")
    );
}
