use std::process::{Command, Output};
use std::sync::OnceLock;

use mimop_testkit::firmware::{
    PICO_SDK_HELLO_SERIAL_LINE, SdkElfs, build_pico_sdk_rp2040, elf_to_uf2,
};
use mimop_testkit::scratch::ScratchDir;

static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

fn invoke(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mimop"))
        .env_remove("MIMOP_RP2040_BOOTROM")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn rom_flash_lenient_state_round_trip() {
    let dir = ScratchDir::new("rom-cli-lenient-state");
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
        "--mmio",
        "lenient",
        "--save-state",
        middle,
        "--save-state-at",
        "10tick",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let strict = invoke(&[
        "run",
        "--load-state",
        middle,
        "--bootrom",
        rp,
        "--mmio",
        "strict",
    ]);
    assert!(!strict.status.success());
    assert!(
        String::from_utf8_lossy(&strict.stderr).contains("disagrees with state file MMIO policy")
    );
    let agreeing = invoke(&[
        "run",
        "--load-state",
        middle,
        "--bootrom",
        rp,
        "--mmio",
        "lenient",
        "--save-state",
        resumed_path,
        "--save-state-at",
        "20tick",
    ]);
    assert!(
        agreeing.status.success(),
        "{}",
        String::from_utf8_lossy(&agreeing.stderr)
    );
    let implicit = invoke(&[
        "run",
        "--load-state",
        middle,
        "--bootrom",
        rp,
        "--save-state",
        resumed_path,
        "--save-state-at",
        "20tick",
    ]);
    assert!(
        implicit.status.success(),
        "{}",
        String::from_utf8_lossy(&implicit.stderr)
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
        "--mmio",
        "lenient",
        "--save-state",
        full,
        "--save-state-at",
        "20tick",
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
fn rom_flash_state_requires_matching_rom() {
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
    let expected_hash = mimop_rp2040::bootrom::BootRom::new(&image)
        .unwrap()
        .sha256_hex()
        .to_string();
    std::fs::write(&rom, &image).unwrap();
    let wrong_rom = dir.join("other-rom.bin");
    image[0x200] = 1;
    std::fs::write(&wrong_rom, image).unwrap();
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
        "10tick",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let conflict = invoke(&["run", "--load-state", middle, "--boot", "rom-flash"]);
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--load-state"));
    let missing = invoke(&["run", "--load-state", middle]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains(&expected_hash));
    let missing_env_rom = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .env("MIMOP_RP2040_BOOTROM", dir.join("missing-rom.bin"))
        .args(["run", "--load-state", middle])
        .output()
        .unwrap();
    assert!(!missing_env_rom.status.success());
    let missing_env_stderr = String::from_utf8_lossy(&missing_env_rom.stderr);
    assert!(missing_env_stderr.contains(&expected_hash));
    assert!(missing_env_stderr.contains("MIMOP_RP2040_BOOTROM"));
    let mismatch = invoke(&[
        "run",
        "--load-state",
        middle,
        "--bootrom",
        wrong_rom.to_str().unwrap(),
    ]);
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains(&expected_hash));
    let resumed_run = invoke(&[
        "run",
        "--load-state",
        middle,
        "--bootrom",
        rp,
        "--save-state",
        resumed_path,
        "--save-state-at",
        "20tick",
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
        "20tick",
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
    let from_env = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .env("MIMOP_RP2040_BOOTROM", rp)
        .args(["run", "--load-state", middle, "--steps", "1"])
        .output()
        .unwrap();
    assert!(
        from_env.status.success(),
        "{}",
        String::from_utf8_lossy(&from_env.stderr)
    );

    let direct = dir.join("direct.state");
    let direct_save = invoke(&[
        "run",
        fw,
        "--load-addr",
        "0x20000100",
        "--save-state",
        direct.to_str().unwrap(),
        "--save-state-at",
        "10tick",
    ]);
    assert!(
        direct_save.status.success(),
        "{}",
        String::from_utf8_lossy(&direct_save.stderr)
    );
    let direct_restore = invoke(&[
        "run",
        "--load-state",
        direct.to_str().unwrap(),
        "--bootrom",
        rp,
    ]);
    assert!(!direct_restore.status.success());
    assert!(String::from_utf8_lossy(&direct_restore.stderr).contains("DirectElf"));
    let direct_with_env = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .env("MIMOP_RP2040_BOOTROM", dir.join("missing-rom.bin"))
        .args([
            "run",
            "--load-state",
            direct.to_str().unwrap(),
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        direct_with_env.status.success(),
        "{}",
        String::from_utf8_lossy(&direct_with_env.stderr)
    );
}

#[test]
fn rom_flash_restore_uses_saved_stepping_for_supplied_rom() {
    let dir = ScratchDir::new("rom-cli-b0-state");
    let firmware = dir.join("firmware.bin");
    let rom = dir.join("b0-rom.bin");
    let state = dir.join("b0.state");
    std::fs::write(&firmware, [0xfe, 0xe7]).unwrap();
    let mut image = vec![0u8; 16384];
    image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    image[0x10..0x14].copy_from_slice(b"Mu\x01\x01");
    image[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
    std::fs::write(&rom, image).unwrap();
    let saved = invoke(&[
        "run",
        firmware.to_str().unwrap(),
        "--load-addr",
        "0x10000100",
        "--boot",
        "rom-flash",
        "--revision",
        "b0",
        "--bootrom",
        rom.to_str().unwrap(),
        "--save-state",
        state.to_str().unwrap(),
        "--save-state-at",
        "10tick",
    ]);
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let restored = invoke(&[
        "run",
        "--load-state",
        state.to_str().unwrap(),
        "--bootrom",
        rom.to_str().unwrap(),
        "--steps",
        "1",
    ]);
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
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
        assert!(String::from_utf8_lossy(&missing.stderr).contains("MIMOP_RP2040_BOOTROM"));
        let wrong = invoke(&[subcommand, fw, "--boot", "rom-flash", "--bootrom", rp]);
        assert_eq!(wrong.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&wrong.stderr).contains("wrong size: 4 bytes (expected 16384)")
        );
        let from_env = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .env("MIMOP_RP2040_BOOTROM", rp)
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
        for board in ["arduino-uno", "nucleo-f411re"] {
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
        "--revision",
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
    assert!(mismatch_error.contains("--revision"), "{mismatch_error}");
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
    let Some(fw) = mimop_testkit::firmware::build_embassy(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let dir = ScratchDir::new("rom-cli-direct");
    let firmware = dir.join("embassy.elf");
    std::fs::write(&firmware, &fw.hello).unwrap();
    let path = firmware.to_str().unwrap();
    let args = ["run", path, "--board", "pico", "--timeout", "16500000tick"];
    let baseline = invoke(&args);
    let direct = invoke(&[
        "run",
        path,
        "--board",
        "pico",
        "--timeout",
        "16500000tick",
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
    let Some(rom) = mimop_testkit::bootrom::supplied_rp2040_rom() else {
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
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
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
            "50000000tick",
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
    let fallback = Command::new(env!("CARGO_BIN_EXE_mimop"))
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
            "50000000tick",
        ])
        .output()
        .unwrap();
    assert_eq!(fallback.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&fallback.stderr)
            .contains("rom-flash requires a flash-range payload")
    );
}

#[test]
fn uf2_boots_through_the_usb_drive_when_supplied() {
    let (Some(rom), Some(fw)) = (
        mimop_testkit::bootrom::supplied_rp2040_rom(),
        FIRMWARE
            .get_or_init(|| build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")))
            .as_ref(),
    ) else {
        return;
    };
    let dir = ScratchDir::new("rom-cli-usb");
    let run = |name: &str, data: &[u8], options: &[&str]| {
        let firmware = dir.join(name);
        std::fs::write(&firmware, data).unwrap();
        Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args(["run", firmware.to_str().unwrap()])
            .args(["--board", "pico", "--boot", "rom-usb", "--verbose"])
            .args(options)
            .args(["--bootrom", rom.to_str().unwrap()])
            .args(["--timeout", "3s"])
            .output()
            .unwrap()
    };
    let uf2 = elf_to_uf2(&fw.hello_serial).unwrap();
    let [selected, fixed] = [&[][..], &["--fixed-sys-clock"]].map(|options| {
        let output = run("hello.uf2", &uf2, options);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{stderr}");
        assert!(output.stdout.starts_with(PICO_SDK_HELLO_SERIAL_LINE));
        stderr
            .lines()
            .find(|line| line.contains("UF2 copied over USB"))
            .unwrap_or_else(|| panic!("{stderr}"))
            .to_owned()
    });
    // The option already holds while the boot ROM receives the file.
    assert_ne!(selected, fixed);

    // A project takes the ROM from the environment.
    std::fs::write(
        dir.join("mimop.toml"),
        "format_version = 1\nname = \"usb\"\n[[boards]]\nid = \"main\"\ntype = \"pico\"\nfirmware = \"hello.uf2\"\nboot = \"rom-usb\"\n",
    )
    .unwrap();
    let project = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(["run", dir.path().to_str().unwrap(), "--timeout", "3s"])
        .env("MIMOP_RP2040_BOOTROM", &rom)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&project.stderr);
    assert!(project.status.success(), "{stderr}");
    assert!(project.stdout.starts_with(PICO_SDK_HELLO_SERIAL_LINE));

    let elf = run("hello.elf", &fw.hello_serial, &[]);
    assert_eq!(elf.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&elf.stderr).contains("takes UF2 files"));
}
