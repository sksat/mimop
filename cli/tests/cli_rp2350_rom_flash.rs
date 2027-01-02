use std::process::Command;

use mimop_testkit::scratch::ScratchDir;

#[test]
fn picotool_style_uf2_accepts_arm_secure_and_skips_absolute_workaround() {
    let dir = ScratchDir::new("rp2350-cli-picotool-uf2");
    let rom = dir.join("rom.bin");
    let uf2 = dir.join("app.uf2");
    let mut bytes = mimop_rp2350::bootrom::ROM_IMAGE.to_vec();
    bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x601u32.to_le_bytes());
    bytes[0x600..0x602].copy_from_slice(&0xe7feu16.to_le_bytes());
    std::fs::write(&rom, bytes).unwrap();
    let block = |address: u32, number: u32, family: u32| {
        let mut data = [0u8; 512];
        data[..4].copy_from_slice(&0x0a32_4655u32.to_le_bytes());
        data[4..8].copy_from_slice(&0x9e5d_5157u32.to_le_bytes());
        data[8..12].copy_from_slice(&0x2000u32.to_le_bytes());
        data[12..16].copy_from_slice(&address.to_le_bytes());
        data[16..20].copy_from_slice(&256u32.to_le_bytes());
        data[20..24].copy_from_slice(&number.to_le_bytes());
        data[24..28].copy_from_slice(&2u32.to_le_bytes());
        data[28..32].copy_from_slice(&family.to_le_bytes());
        data[508..512].copy_from_slice(&0x0ab1_6f30u32.to_le_bytes());
        data
    };
    let mut data = Vec::new();
    // The workaround of RP2350-E10 comes first.
    data.extend_from_slice(&block(0x10ff_ff00, 0, 0xe48b_ff57));
    data.extend_from_slice(&block(0x1000_0000, 0, 0xe48b_ff59));
    data.extend_from_slice(&block(0x1000_0100, 1, 0xe48b_ff59));
    std::fs::write(&uf2, &data).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args([
                "run",
                uf2.to_str().unwrap(),
                "--board",
                "pico2",
                "--boot",
                "rom-flash",
                "--bootrom",
                rom.to_str().unwrap(),
                "--steps",
                "1",
            ])
            .output()
            .unwrap()
    };
    let accepted = run();
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    std::fs::write(&uf2, block(0x1000_0000, 0, 0xe48b_ff56)).unwrap();
    let rejected = run();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("0xe48bff56"));
}

#[test]
fn validates_rp2350_rom_flash_arguments() {
    let dir = ScratchDir::new("rp2350-cli-arguments");
    let image = dir.join("image.bin");
    std::fs::write(&image, [0xff; 4]).unwrap();
    for board in ["pico2", "xiao-rp2350"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .env_remove("MIMOP_RP2350_BOOTROM")
            .args([
                "run",
                image.to_str().unwrap(),
                "--board",
                board,
                "--boot",
                "rom-flash",
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("MIMOP_RP2350_BOOTROM"));
    }
    let rom = dir.join("rom.bin");
    let mut bytes = vec![0; mimop_rp2350::bootrom::ROM_SIZE];
    bytes[..4].copy_from_slice(&0xf000_0000u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0xa1u32.to_le_bytes());
    bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
    std::fs::write(&rom, bytes).unwrap();
    let mismatch = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            image.to_str().unwrap(),
            "--board",
            "pico2",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--revision",
            "A2",
            "--load-addr",
            "0x10000000",
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("--revision"));
    let uf2 = dir.join("sram.uf2");
    let mut block = [0u8; 512];
    block[0..4].copy_from_slice(&0x0a32_4655u32.to_le_bytes());
    block[4..8].copy_from_slice(&0x9e5d_5157u32.to_le_bytes());
    block[8..12].copy_from_slice(&0x2000u32.to_le_bytes());
    block[12..16].copy_from_slice(&0x2000_0000u32.to_le_bytes());
    block[16..20].copy_from_slice(&256u32.to_le_bytes());
    block[24..28].copy_from_slice(&1u32.to_le_bytes());
    block[28..32].copy_from_slice(&0xe48b_ff59u32.to_le_bytes());
    block[508..512].copy_from_slice(&0x0ab1_6f30u32.to_le_bytes());
    std::fs::write(&uf2, block).unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            uf2.to_str().unwrap(),
            "--board",
            "pico2",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("starts a UF2 file for RAM only from its USB drive")
    );
    block[12..16].copy_from_slice(&0x1000_0000u32.to_le_bytes());
    let flash_uf2 = dir.join("flash.uf2");
    std::fs::write(&flash_uf2, block).unwrap();
    let accepted = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            flash_uf2.to_str().unwrap(),
            "--board",
            "pico2",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--steps",
            "1",
            "--verbose",
        ])
        .output()
        .unwrap();
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    assert!(String::from_utf8_lossy(&accepted.stderr).contains("unknown RP2350 boot ROM SHA-256"));
    let riscv = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            image.to_str().unwrap(),
            "--board",
            "pico2",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--arch",
            "riscv",
        ])
        .output()
        .unwrap();
    assert!(!riscv.status.success());
}

#[test]
fn real_rom_cli_save_and_resume() {
    let Some(rom) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let dir = ScratchDir::new("rp2350-cli-state");
    let image = dir.join("image.bin");
    let state = dir.join("state.bin");
    std::fs::write(&image, [0xff; 4]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            image.to_str().unwrap(),
            "--board",
            "pico2",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--load-addr",
            "0x10000000",
            "--mmio",
            "lenient",
            "--save-state",
            state.to_str().unwrap(),
            "--save-state-at",
            "10tick",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let resume = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--bootrom",
            rom.to_str().unwrap(),
            "--steps",
            "1",
            "--mmio",
            "lenient",
        ])
        .output()
        .unwrap();
    assert!(
        resume.status.success(),
        "{}",
        String::from_utf8_lossy(&resume.stderr)
    );
    let from_env = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .env("MIMOP_RP2350_BOOTROM", &rom)
        .args([
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        from_env.status.success(),
        "{}",
        String::from_utf8_lossy(&from_env.stderr)
    );

    let missing = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .env_remove("MIMOP_RP2350_BOOTROM")
        .args([
            "run",
            "--load-state",
            state.to_str().unwrap(),
            "--steps",
            "1",
        ])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("must be supplied"));
}

#[test]
fn xiao_real_rom_cli_accepts_flash_binary() {
    let Some(rom) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let dir = ScratchDir::new("xiao-rp2350-cli-flash");
    let image = dir.join("image.bin");
    std::fs::write(&image, [0xff; 4]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            image.to_str().unwrap(),
            "--board",
            "xiao-rp2350",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--load-addr",
            "0x10000000",
            "--steps",
            "10",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn real_rom_cli_hello_serial() {
    let Some(rom) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let dir = ScratchDir::new("rp2350-cli-hello");
    let image = dir.join("hello.elf");
    std::fs::write(&image, fw.hello_serial).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            image.to_str().unwrap(),
            "--board",
            "pico2",
            "--boot",
            "rom-flash",
            "--bootrom",
            rom.to_str().unwrap(),
            "--timeout",
            "4000000tick",
            "--verbose",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output
            .stdout
            .starts_with(mimop_testkit::firmware::PICO_SDK_HELLO_SERIAL_LINE)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("RP2350-A4"));
    let direct_state = dir.join("direct.state");
    let direct = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            image.to_str().unwrap(),
            "--board",
            "pico2",
            "--save-state",
            direct_state.to_str().unwrap(),
            "--save-state-at",
            "10tick",
        ])
        .output()
        .unwrap();
    assert!(
        direct.status.success(),
        "{}",
        String::from_utf8_lossy(&direct.stderr)
    );
    let rejected = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args([
            "run",
            "--load-state",
            direct_state.to_str().unwrap(),
            "--bootrom",
            rom.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("DirectElf"));
}

#[test]
fn uf2_boots_through_the_usb_drive_when_supplied() {
    use mimop_testkit::firmware::{
        PICO_SDK_HELLO_SERIAL_LINE, UF2_RP2350_ARM_S, build_pico_sdk_rp2350, elf_to_uf2_family,
    };
    let (Some(rom), Some(fw)) = (
        mimop_testkit::bootrom::supplied_rp2350_rom(),
        build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")),
    ) else {
        return;
    };
    let dir = ScratchDir::new("rp2350-cli-usb");
    let firmware = dir.join("hello.uf2");
    let uf2 = elf_to_uf2_family(&fw.hello_serial, UF2_RP2350_ARM_S).unwrap();
    std::fs::write(&firmware, uf2).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(["run", firmware.to_str().unwrap(), "--board", "pico2"])
        .args(["--boot", "rom-usb", "--verbose", "--timeout", "5s"])
        .args(["--bootrom", rom.to_str().unwrap()])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.starts_with(PICO_SDK_HELLO_SERIAL_LINE));
    assert!(stderr.contains("UF2 copied over USB"), "{stderr}");
}
