use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_rp2040::bootrom::{BootMode, BootRom, ROM_SIZE};
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::firmware::{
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
    image[16..20].copy_from_slice(b"Mu\x01\x03");
    BootRom::new(image).unwrap()
}

fn run_to_uart(sys: &mut Rp2040System, custom_app: bool) {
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
    if custom_app {
        assert_eq!(
            sys.core0.scs.read(0xe000_ed08, sys.current_tick.0),
            Some(0x1000_0100)
        );
    }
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
    run_to_uart(&mut sys, true);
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
    let Some(path) = mimop_testkit::bootrom::supplied_rp2040_rom() else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        rom.identify().unwrap().name,
        "RP2040-B2 (pico-bootrom-rp2040 release b2)"
    );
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
            eprintln!("boot2-entry tick: {}", sys.current_tick.0);
            break;
        }
        sys.step_one();
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
    }
    assert!(reached_boot2, "ROM did not reach boot2 entry");
    let mut output = Vec::new();
    while sys.current_tick.0 < 50_000_000 && output.len() < PICO_SDK_HELLO_SERIAL_LINE.len() {
        sys.step_one();
        assert!(!sys.is_halted(), "{}", sys.debug_summary());
        let bytes = sys.periph.uart0.drain_tx();
        if !bytes.is_empty() && output.is_empty() {
            eprintln!("first-UART tick: {}", sys.current_tick.0);
        }
        output.extend(bytes);
    }
    assert_eq!(output, PICO_SDK_HELLO_SERIAL_LINE);
    assert_eq!(
        sys.core0.scs.read(0xe000_ed08, sys.current_tick.0),
        Some(0x2000_0000)
    );
}

#[test]
fn b2_mask_rom_blank_flash_releases_usb_reset_when_supplied() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2040_rom() else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    // RP2040 §§2.8.4 and 2.14. Observe the reset pulse before waiting for a host.
    let mut asserted = false;
    while sys.current_tick.0 < 50_000_000 && !sys.is_halted() {
        sys.step_one();
        let reset = sys.periph.resets.read(0) & (1 << 24) != 0;
        if asserted && !reset {
            return;
        }
        asserted |= reset;
    }
    panic!("{}", sys.debug_summary());
}

#[test]
fn b2_mask_rom_flash_program_sdk_example_when_supplied() {
    rom_flash_program(false);
}

/// RP2040 §2.6.3.2. ROM maintenance must make programmed bytes visible with clean fills enabled.
#[test]
fn exact_rom_flash_program_when_supplied() {
    rom_flash_program(true);
}

fn rom_flash_program(exact: bool) {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2040_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    sys.load_elf(&fw.flash_program).unwrap();
    sys.configure_xip_cache(exact, false);
    let mut output = Vec::new();
    while sys.current_tick.0 < 50_000_000
        && !output
            .windows(b"Programming successful!".len())
            .any(|w| w == b"Programming successful!")
    {
        sys.run_until(Tick(sys.current_tick.0 + 100_000));
        assert!(
            !sys.is_halted(),
            "{}\n{}",
            sys.debug_summary(),
            String::from_utf8_lossy(&output)
        );
        output.extend(sys.periph.uart0.drain_tx());
    }
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("Programming successful!"), "{text}");
    assert!(!text.contains("Programming failed!"));
    let generated = text
        .split("Generated random data:")
        .nth(1)
        .unwrap()
        .split("Erasing target region")
        .next()
        .unwrap();
    let erased = text
        .split("Done. Read back target region:")
        .nth(1)
        .unwrap()
        .split("Programming target region")
        .next()
        .unwrap();
    let hex_bytes = |section: &str| -> Vec<u8> {
        section
            .split_whitespace()
            .filter(|word| word.len() == 2 && word.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|word| u8::from_str_radix(word, 16).unwrap())
            .collect()
    };
    let expected = hex_bytes(generated);
    assert_eq!(expected.len(), 256);
    assert_eq!(hex_bytes(erased), vec![0xff; 256]);
    assert_eq!(
        &sys.bus.flash().as_slice()[256 * 1024..256 * 1024 + 256],
        expected.as_slice()
    );
    if exact {
        return;
    }
    let mut direct = Rp2040System::new();
    direct.load_elf(&fw.flash_program).unwrap();
    let mut direct_output = Vec::new();
    while direct.current_tick.0 < 50_000_000
        && !direct.is_halted()
        && !direct_output
            .windows(b"Programming successful!".len())
            .any(|w| w == b"Programming successful!")
    {
        direct.run_until(Tick(direct.current_tick.0 + 100_000));
        direct_output.extend(direct.periph.uart0.drain_tx());
    }
    if direct_output
        .windows(b"Programming successful!".len())
        .any(|w| w == b"Programming successful!")
    {
        assert_eq!(direct_output, output);
    }
}

fn synthetic_boot2_system(fw: &mimop_testkit::firmware::SdkElfs, app: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(synthetic_rom()))
        .unwrap();
    sys.load_elf(&fw.hello_serial).unwrap();
    let boot2 = sys.bus.flash().as_slice()[..256].to_vec();
    sys.load_elf(app).unwrap();
    sys.bus.flash_mut().load(0x1000_0000, &boot2);
    sys.start_rom_flash_boot2_for_test().unwrap();
    sys
}

fn drive_to_fixed_tick(mut sys: Rp2040System, kind: u8, limit: u64) -> (Rp2040System, Vec<u8>) {
    match kind {
        0 => sys.run_until(Tick(limit)),
        1 => {
            while sys.current_tick.0 < limit && !sys.is_halted() {
                sys.step_one();
            }
        }
        _ => {
            while sys.current_tick.0 < limit && !sys.is_halted() {
                sys.run_until(Tick((sys.current_tick.0 + 777).min(limit)));
            }
        }
    }
    let output = sys.periph.uart0.drain_tx();
    (sys, output)
}

fn assert_driver_equivalence(mut systems: Vec<(Rp2040System, Vec<u8>)>, limit: u64) {
    let (reference, reference_output) = systems.remove(0);
    assert_eq!(reference.current_tick.0, limit);
    assert!(reference_output.starts_with(PICO_SDK_HELLO_SERIAL_LINE));
    for (sys, output) in systems {
        assert_eq!(sys.current_tick, reference.current_tick);
        assert_eq!(sys.core0.cpu.pc, reference.core0.cpu.pc);
        assert_eq!(sys.core0.cpu.r, reference.core0.cpu.r);
        assert_eq!(sys.core0.cpu.sp_main, reference.core0.cpu.sp_main);
        assert_eq!(sys.core0.cpu, reference.core0.cpu);
        assert_eq!(output, reference_output);
        assert_eq!(sys.bus.xip().size(), reference.bus.xip().size());
        assert_eq!(sys.bus.xip().as_slice(), reference.bus.xip().as_slice());
        assert_eq!(sys.bus.flash().as_slice(), reference.bus.flash().as_slice());
        assert_eq!(
            sys.periph.qspi.readiness(),
            reference.periph.qspi.readiness()
        );
        assert_eq!(
            sys.periph.qspi.flash.quad_enabled(),
            reference.periph.qspi.flash.quad_enabled()
        );
        assert_eq!(
            sys.periph.qspi.flash.continuous_read(),
            reference.periph.qspi.flash.continuous_read()
        );
    }
}

#[test]
fn synthetic_boot2_drivers_reach_identical_fixed_state() {
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let Some(app) = app_elf() else { return };
    let limit = 1_000_000;
    let systems = (0..3)
        .map(|kind| drive_to_fixed_tick(synthetic_boot2_system(&fw, &app), kind, limit))
        .collect();
    assert_driver_equivalence(systems, limit);
}

#[test]
fn real_rom_drivers_reach_identical_fixed_state_when_supplied() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2040_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let make = || {
        let mut sys = Rp2040System::new();
        sys.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
        sys.load_elf(&fw.hello_serial).unwrap();
        sys
    };
    let limit = 1_000_000;
    let systems = (0..3)
        .map(|kind| drive_to_fixed_tick(make(), kind, limit))
        .collect();
    assert_driver_equivalence(systems, limit);
}

fn assert_boot_continuation(make: impl Fn() -> Rp2040System, real_rom: bool) {
    let limit = 1_000_000;
    let mut probe = make();
    let mut boot2_entry = None;
    let mut mid_transfer = None;
    let mut continuous_setup = None;
    let mut last_closed = None;
    let mut gate_open = None;
    let mut app_start = None;
    while probe.current_tick.0 < limit {
        let tick = probe.current_tick.0;
        let closed = probe.bus.xip().size() == 0;
        if closed {
            last_closed = Some(tick);
        } else if gate_open.is_none() {
            gate_open = Some(tick);
        }
        if probe.core0.cpu.pc == 0x2004_1f00 && boot2_entry.is_none() {
            boot2_entry = Some(tick);
        }
        if boot2_entry.is_some() && probe.periph.qspi.ssi.next_event_tick().is_some() {
            if mid_transfer.is_none() {
                mid_transfer = Some(tick);
            }
            if closed && probe.periph.qspi.flash.quad_enabled() && continuous_setup.is_none() {
                continuous_setup = Some(tick);
            }
        }
        if app_start.is_none()
            && !closed
            && (0x1000_0000..0x1100_0000).contains(&probe.core0.cpu.pc)
        {
            app_start = Some(tick);
        }
        if gate_open.is_some() && app_start.is_some() && mid_transfer.is_some() {
            break;
        }
        probe.step_one();
        assert!(!probe.is_halted(), "{}", probe.debug_summary());
    }
    let mid_transfer = mid_transfer.expect("boot2 did not schedule an SSI transfer");
    let last_closed = last_closed.expect("XIP gate was never closed");
    let gate_open = gate_open.expect("XIP gate never opened");
    let app_start = app_start.expect("application did not start");
    let mut checkpoints = Vec::new();
    if real_rom {
        checkpoints.push(("ROM code", 100));
    }
    checkpoints.push((
        "boot2 entry",
        boot2_entry.expect("boot2 entry not observed"),
    ));
    checkpoints.push(("SSI transfer", mid_transfer));
    checkpoints.push((
        "continuous-read setup",
        continuous_setup.expect("no SSI transfer pending in quad mode with the XIP gate closed"),
    ));
    checkpoints.push(("last closed XIP gate", last_closed));
    checkpoints.push(("application XIP", app_start));
    assert!(mid_transfer < gate_open);
    assert!(last_closed < gate_open);

    let (reference, reference_output) = drive_to_fixed_tick(make(), 0, limit);
    assert!(reference_output.starts_with(PICO_SDK_HELLO_SERIAL_LINE));
    let reference_state = reference.save_state().unwrap();
    for (phase, tick) in checkpoints {
        let mut before = make();
        before.run_until(Tick(tick));
        assert_eq!(before.current_tick.0, tick, "{phase}");
        assert!(!before.is_halted(), "{phase}: {}", before.debug_summary());
        if phase == "ROM code" {
            assert!(before.core0.cpu.pc < ROM_SIZE as u32);
        }
        if phase == "boot2 entry" {
            assert_eq!(before.core0.cpu.pc, 0x2004_1f00);
        }
        if phase == "SSI transfer" {
            assert!(before.periph.qspi.ssi.next_event_tick().is_some());
            assert_eq!(before.bus.xip().size(), 0);
        }
        if phase == "continuous-read setup" {
            assert!(before.periph.qspi.ssi.next_event_tick().is_some());
            assert!(before.periph.qspi.flash.quad_enabled());
            assert_eq!(before.bus.xip().size(), 0);
        }
        if phase == "last closed XIP gate" {
            assert_eq!(before.bus.xip().size(), 0);
        }
        if phase == "application XIP" {
            assert!(before.bus.xip().size() > 0);
        }
        eprintln!("{phase} checkpoint tick: {tick}");
        let mut output = before.periph.uart0.drain_tx();
        let state = before.save_state().unwrap();
        let mut restored = Rp2040System::new();
        if let BootMode::RomFlash(rom) = before.boot_mode() {
            restored
                .set_boot_mode(BootMode::RomFlash(rom.clone()))
                .unwrap();
        }
        restored.restore_state(&state).unwrap();
        assert_eq!(restored.save_state().unwrap(), state, "{phase}");
        restored.run_until(Tick(limit));
        assert_eq!(restored.current_tick.0, limit, "{phase}");
        output.extend(restored.periph.uart0.drain_tx());
        assert_eq!(output, reference_output, "{phase}");
        assert_eq!(restored.save_state().unwrap(), reference_state, "{phase}");
        assert_eq!(
            restored.bus.xip().size(),
            reference.bus.xip().size(),
            "{phase}"
        );
    }
}

#[test]
fn synthetic_boot2_state_continues_through_ssi_and_xip() {
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        eprintln!("synthetic boot2 continuation skipped: SDK toolchain unavailable");
        return;
    };
    let Some(app) = app_elf() else {
        eprintln!("synthetic boot2 continuation skipped: app toolchain unavailable");
        return;
    };
    assert_boot_continuation(|| synthetic_boot2_system(&fw, &app), false);
}

#[test]
fn real_rom_state_continues_through_rom_boot2_and_xip_when_supplied() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2040_rom() else {
        eprintln!("real ROM continuation skipped: ROM not supplied");
        return;
    };
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        eprintln!("real ROM continuation skipped: SDK toolchain unavailable");
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    assert_boot_continuation(
        || {
            let mut sys = Rp2040System::new();
            sys.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
            sys.load_elf(&fw.hello_serial).unwrap();
            sys
        },
        true,
    );
}
