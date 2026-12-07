use essiun_core::time::Tick;
use essiun_rp2040::bootrom::{BootMode, BootRom, ROM_SIZE};
use essiun_rp2040::system::Rp2040System;
use essiun_testkit::firmware::{
    PICO_SDK_HELLO_SERIAL_LINE, PicoSdkPlatform, PicoSdkProject, build_pico_sdk_freestanding,
    build_pico_sdk_rp2040,
};

fn app_elf() -> Option<Vec<u8>> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/firmware");
    let startup = dir.join("rom_boot2_uart_startup.S");
    let app = dir.join("rom_boot2_uart.c");
    build_pico_sdk_freestanding(&PicoSdkProject {
        platform: PicoSdkPlatform::Rp2040,
        sources: &[startup.as_path(), app.as_path()],
        linker_script: &dir.join("rom_boot2_uart.ld"),
        root_symbol: "rom_boot2_vectors",
    })
}

fn synthetic_rom() -> BootRom {
    // Only the CI boot2 path uses this header; no licensed ROM bytes are embedded.
    let mut image = vec![0; ROM_SIZE];
    image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    image[16..19].copy_from_slice(b"Mu\x01");
    BootRom::new(image).unwrap()
}

fn run_to_uart(sys: &mut Rp2040System) {
    let mut output = Vec::new();
    let start = sys.current_tick.0;
    for step in 1..=400 {
        let limit = start + step * 100_000;
        sys.run_until(Tick(limit));
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        output.extend(sys.periph.uart0.drain_tx());
        if output.len() >= PICO_SDK_HELLO_SERIAL_LINE.len() {
            break;
        }
    }
    assert_eq!(output, PICO_SDK_HELLO_SERIAL_LINE);
    assert_eq!(
        sys.core0.scs.read(0xe000_ed08, sys.current_tick.0),
        Some(0x1000_0100)
    );
}

#[test]
fn sdk_boot2_to_uart_without_rom_binary() {
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let Some(app) = app_elf() else { return };
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(synthetic_rom()))
        .unwrap();
    sys.load_elf(&fw.hello_serial).unwrap();
    let boot2 = sys.bus.flash().as_slice()[..256].to_vec();
    sys.load_elf(&app).unwrap();
    sys.bus.flash_mut().load(0x1000_0000, &boot2);
    sys.start_rom_flash_boot2_for_test().unwrap();
    assert_eq!(sys.core0.cpu.pc, 0x2004_1f00);
    assert_eq!(sys.bus.sram().read32(0x2004_1fec), Some(0xe000_ed08));
    run_to_uart(&mut sys);
    assert!(sys.periph.qspi.flash.quad_enabled());
    assert!(sys.periph.qspi.flash.continuous_read());
    assert!(sys.bus.xip().size() > 0);
}

#[test]
fn rom_flash_load_accepts_missing_boot2_without_changing_reset_state() {
    let Some(app) = app_elf() else { return };
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(synthetic_rom()))
        .unwrap();
    sys.load_elf(&app).unwrap();
    assert_eq!(sys.core0.cpu.pc, 0x100);
    assert_eq!(sys.core0.cpu.sp_main, 0x2004_2000);
    assert_eq!(sys.core0.scs.read(0xe000_ed08, 0), Some(0));
    assert!(sys.start_rom_flash_boot2_for_test().is_err());
}

#[test]
fn b2_mask_rom_power_on_to_uart_when_supplied() {
    let Ok(path) = std::env::var("ESSIUN_RP2040_BOOTROM") else {
        eprintln!(
            "skipping real ROM E2E: ESSIUN_RP2040_BOOTROM is unset (independent of ESSIUN_REQUIRE_FIRMWARE)"
        );
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    sys.load_elf(&fw.hello_serial).unwrap();
    let mut reached_boot2 = false;
    while sys.current_tick.0 < 50_000_000 {
        if sys.core0.cpu.pc == 0x2004_1f00 {
            reached_boot2 = true;
            break;
        }
        sys.step_one();
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
    }
    assert!(reached_boot2, "ROM did not reach boot2 entry");
    run_to_uart(&mut sys);
}
