use super::*;
use crate::bootrom::{BootMode, BootRom, ROM_SIZE};
use mimop::bus::BusAccessor;
use mimop::state::SaveState;

fn rom_system() -> Rp2040System {
    let mut bytes = vec![0; ROM_SIZE];
    bytes[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    bytes[16..20].copy_from_slice(b"Mu\x01\x03");
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::RomFlash(BootRom::new(bytes).unwrap()))
        .unwrap();
    sys
}

fn write(sys: &mut Rp2040System, addr: u32, value: u32) {
    assert!(sysctrl::write(
        &mut sys.periph,
        &mut sys.bus,
        &mut sys.effects,
        addr,
        value,
        WriteKind::Normal,
        sys.current_tick.0
    ));
}

#[test]
fn direct_elf_maps_flash_hardware_for_sdk_boot2() {
    let mut sys = Rp2040System::new();
    sys.set_boot_mode(BootMode::DirectElf).unwrap();
    for (addr, value) in [
        (0x4001_800c, 31),
        (0x4002_0004, 0x56),
        (0x1400_0000, 3),
        (0x1800_0058, 0x5153_5049),
    ] {
        assert_eq!(
            sysctrl::read_timed(&mut sys.periph, &mut sys.bus, addr, 0),
            Some(value)
        );
    }
    // RP2040 §§2.21–2.22. PLATFORM is read-only in either boot mode.
    write(&mut sys, 0x4006_c000, 0);
    assert_eq!(sysctrl::read(&sys.periph, 0x4006_c000, 0), Some(1));
    assert_eq!(sysctrl::read(&sys.periph, 0x4000_4000, 0), Some(0));
    assert_eq!(sys.periph.sio.debug_read(0, 0x008), 2);
}

#[test]
fn rom_flash_models_qspi_banks_and_sio_high_gpio() {
    let mut sys = rom_system();
    for addr in [
        0x4001_8000,
        0x4002_0000,
        0x1400_0000,
        0x4000_4000,
        0x4006_c000,
    ] {
        assert!(sysctrl::read(&sys.periph, addr, 0).is_some(), "{addr:#x}");
        assert!(
            sysctrl::read_timed(&mut sys.periph, &mut sys.bus, addr, 0).is_some(),
            "{addr:#x}"
        );
        assert!(
            sysctrl::write(
                &mut sys.periph,
                &mut sys.bus,
                &mut sys.effects,
                addr,
                0,
                WriteKind::Normal,
                0
            ),
            "{addr:#x}"
        );
    }
    assert_eq!(
        sys.periph.sio.debug_read(0, 0x008),
        sys.periph.sio.gpio_hi_in
    );
}

#[test]
fn parked_xip_alias_fetch_has_specific_diagnostic() {
    let mut sys = rom_system();
    sys.core0.cpu.pc = 0x1300_0000;
    sys.step_one();
    assert!(sys.is_halted());
    assert!(
        sys.halt_reason()
            .unwrap()
            .contains("XIP read while SSI not configured")
    );
}

#[test]
fn gate_opens_for_generic_boot2_and_closes_when_ssi_disabled() {
    let mut sys = rom_system();
    sys.bus.flash_mut().load(0x1000_0000, &[0x00, 0xbf]);
    assert!(sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).is_err());
    write(&mut sys, 0x1800_0014, 2); // BAUDR
    write(&mut sys, 0x1800_0000, (31 << 16) | (3 << 8));
    write(&mut sys, 0x1800_00f4, (3 << 24) | (2 << 8) | (6 << 2));
    write(&mut sys, 0x1800_0010, 1); // SER
    write(&mut sys, 0x1800_0008, 1); // SSIENR
    assert_eq!(
        sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).unwrap(),
        0xbf00
    );
    write(&mut sys, 0x4001_800c, 2 << 8);
    assert!(sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).is_err());
    write(&mut sys, 0x4001_800c, 0);
    assert_eq!(
        sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).unwrap(),
        0xbf00
    );
    sys.core0.cpu.pc = 0x1000_0000;
    sys.step_one();
    write(&mut sys, 0x1800_0008, 0);
    assert!(sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).is_err());
    sys.core0.cpu.pc = 0x1000_0000;
    sys.step_one();
    assert!(sys.is_halted());
    assert!(sys.halt_reason().unwrap().contains("XIP read while SSI"));
}

#[test]
fn state_restores_open_xip_gate_and_pending_ssi_transfer() {
    let mut sys = rom_system();
    write(&mut sys, 0x1800_0014, 2);
    write(&mut sys, 0x1800_0000, (31 << 16) | (3 << 8));
    write(&mut sys, 0x1800_00f4, (3 << 24) | (2 << 8) | (6 << 2));
    write(&mut sys, 0x1800_0010, 1);
    write(&mut sys, 0x1800_0008, 1);
    assert_eq!(sys.bus.xip().size(), sys.bus.flash().size());
    let open = sys.save_state().unwrap();
    let mut restored = Rp2040System::new();
    if let BootMode::RomFlash(rom) = sys.boot_mode() {
        restored
            .set_boot_mode(BootMode::RomFlash(rom.clone()))
            .unwrap();
    }
    restored.restore_state(&open).unwrap();
    assert_eq!(restored.bus.xip().size(), restored.bus.flash().size());
    assert_eq!(restored.save_state().unwrap(), open);

    write(&mut sys, 0x1800_0008, 0);
    write(&mut sys, 0x1800_0000, 7 << 16);
    write(&mut sys, 0x1800_0008, 1);
    write(&mut sys, 0x1800_0060, 0x9f);
    assert!(sys.periph.qspi.ssi.next_event_tick().is_some());
    let pending = sys.save_state().unwrap();
    restored.restore_state(&pending).unwrap();
    assert_eq!(
        restored.periph.qspi.ssi.next_event_tick(),
        sys.periph.qspi.ssi.next_event_tick()
    );
    assert_eq!(restored.save_state().unwrap(), pending);
    sys.run_until(mimop::time::Tick(100));
    restored.run_until(mimop::time::Tick(100));
    assert_eq!(restored.save_state().unwrap(), sys.save_state().unwrap());
}

#[test]
fn io_qspi_reset_reopens_xip_after_forced_cs_low() {
    let mut sys = rom_system();
    sys.bus.flash_mut().load(0x1000_0000, &[0x00, 0xbf]);
    write(&mut sys, 0x1800_0014, 2);
    write(&mut sys, 0x1800_0000, (31 << 16) | (3 << 8));
    write(&mut sys, 0x1800_00f4, (3 << 24) | (2 << 8) | (6 << 2));
    write(&mut sys, 0x1800_0010, 1);
    write(&mut sys, 0x1800_0008, 1);
    assert_eq!(
        sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).unwrap(),
        0xbf00
    );

    write(&mut sys, 0x4001_800c, 2 << 8);
    assert_eq!(sys.periph.sio.gpio_hi_in & 2, 0);
    assert!(sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).is_err());

    let resets = sys.periph.resets.read(0);
    write(&mut sys, 0x4000_c000, resets | (1 << 6));
    assert_ne!(sys.periph.sio.gpio_hi_in & 2, 0);
    assert_eq!(
        sys.bus.read16(&MasterId::Cpu0, 0x1000_0000).unwrap(),
        0xbf00
    );
}

#[test]
fn bootsel_and_cs_override_change_ss_input() {
    let mut sys = rom_system();
    assert_eq!(sysctrl::read(&sys.periph, 0x4001_800c, 0), Some(0x1f));
    assert!(sys.periph.qspi.ss_level(false));
    // RP2040 Table 366. Bypass CSn synchronization for first-cycle sampling.
    write(&mut sys, 0x4000_4010, 2);
    sys.set_bootsel(true);
    assert!(!sys.periph.qspi.ss_level(sys.periph.bootsel));
    assert_eq!(sys.periph.qspi.hi_in(sys.periph.bootsel) & 2, 0);
    sys.bus.sram_mut().load(
        0x2000_0000,
        &[
            0x00, 0x48, // ldr r0, [pc, #0]
            0x00, 0x68, // ldr r0, [r0]
            0x08, 0x00, 0x00, 0xd0,
        ],
    );
    sys.core0.cpu.pc = 0x2000_0000;
    sys.step_one();
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0] & 2, 0);
    write(&mut sys, 0x4001_800c, 3 << 8);
    assert!(sys.periph.qspi.ss_level(sys.periph.bootsel));
    sys.core0.cpu.pc = 0x2000_0000;
    sys.step_one();
    sys.step_one();
    assert_ne!(sys.core0.cpu.r[0] & 2, 0);
    write(&mut sys, 0x4001_800c, 2 << 8);
    assert!(!sys.periph.qspi.ss_level(sys.periph.bootsel));
    write(&mut sys, 0x4002_000c, 0x88); // SD1 output disabled, pull-up
    assert_eq!(sys.periph.qspi.hi_in(sys.periph.bootsel) & (1 << 3), 0);
    write(&mut sys, 0x4002_000c, 0xc8);
    assert_ne!(sys.periph.qspi.hi_in(sys.periph.bootsel) & (1 << 3), 0);
    assert_eq!(sysctrl::read(&sys.periph, 0x4006_c000, 0), Some(1));
    assert_eq!(sysctrl::read(&sys.periph, 0x1400_0008, 0), Some(3));
    assert_eq!(
        sysctrl::read(&sys.periph, 0x4000_4008, 0),
        Some(0x1000_0000)
    );
    assert_eq!(sysctrl::read(&sys.periph, 0x4000_4014, 0), Some(0x66));
}

#[test]
fn reset_paths_keep_flash_and_restart_rom() {
    let mut sys = rom_system();
    sys.bus.flash_mut().load(0x1000_0000, &[0x55]);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.run_pin_reset();
    assert_eq!(sys.core0.cpu.pc, 0x100);
    assert_eq!(sys.bus.flash().read8(0x1000_0000), Some(0x55));
    sys.periph.watchdog.set_scratch(4, 0xb007_c0d3);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
    sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    sys.watchdog_reset();
    assert_eq!(sys.core0.cpu.pc, 0x100);
}

#[test]
fn psm_proc0_reset_restarts_rom_after_release() {
    let mut sys = rom_system();
    sys.core0.cpu.pc = 0x2000_0000;
    write(&mut sys, 0x4001_0004, 1 << 15);
    let flags = sys.effects.cpu_flags;
    sys.handle_step_effects(flags);
    assert_eq!(sys.core0.cpu.pc, 0x100);
    assert!(!sys.core0.is_running());
    write(&mut sys, 0x4001_0004, 0);
    let flags = sys.effects.cpu_flags;
    sys.handle_step_effects(flags);
    assert!(sys.core0.is_running());
}

#[test]
fn boot2_helper_requires_crc_and_preserves_rom_vector() {
    let mut sys = rom_system();
    assert!(sys.start_rom_flash_boot2_for_test().is_err());
    let mut block = [0u8; 256];
    block[0..2].copy_from_slice(&0xbf00u16.to_le_bytes());
    let crc = crate::boot2::boot2_crc32(&block[..252]);
    block[252..].copy_from_slice(&crc.to_le_bytes());
    sys.bus.flash_mut().load(0x1000_0000, &block);
    sys.start_rom_flash_boot2_for_test().unwrap();
    assert_eq!(sys.core0.cpu.pc, 0x2004_1f00);
    assert_eq!(sys.core0.cpu.sp_main, 0x2004_1f00);
    assert_eq!(sys.bus.sram().read8(0x2004_1f00), Some(0));
    assert_eq!(sys.bus.xip().size(), 0);
}

#[test]
fn rom_usb_reset_allows_execution_to_continue() {
    let mut sys = rom_system();
    write(&mut sys, 0x4000_c000, 1 << 24);
    let flags = sys.effects.cpu_flags;
    sys.handle_step_effects(flags);
    assert!(!sys.is_halted());
}

#[test]
fn unrelated_qspi_writes_do_not_dirty_direct_elf_code() {
    let mut sys = Rp2040System::new();
    let flushes = sys.code_cache_flushes();
    for (addr, mapped) in [(0x4001_800c, true), (0x4000_4014, true)] {
        assert_eq!(
            sysctrl::write(
                &mut sys.periph,
                &mut sys.bus,
                &mut sys.effects,
                addr,
                0x66,
                WriteKind::Normal,
                sys.current_tick.0
            ),
            mapped
        );
    }
    assert!(!sys.bus.is_code_dirty());
    sys.step_one();
    assert_eq!(sys.code_cache_flushes(), flushes);
    assert_eq!(sys.periph.sio.read(0, 8), 2);
}

#[test]
fn mode_change_after_flash_load_preserves_image() {
    let mut sys = Rp2040System::new();
    sys.load_flash_bytes(0x1000_0000, &[0x42]).unwrap();
    let rom = match rom_system().boot_mode().clone() {
        BootMode::RomFlash(rom) => rom,
        BootMode::DirectElf => unreachable!(),
    };
    assert!(sys.set_boot_mode(BootMode::RomFlash(rom)).is_err());
    assert_eq!(sys.bus.flash().read8(0x1000_0000), Some(0x42));
    assert!(matches!(sys.boot_mode(), BootMode::DirectElf));
}

const XIP: u32 = 0x1000_0000;
const SRAM: u32 = 0x2000_0000;

fn enable_xip(sys: &mut Rp2040System) {
    for (offset, value) in [
        (0x14, 2),
        (0x00, (31 << 16) | (3 << 8)),
        (0xf4, (3 << 24) | (2 << 8) | (6 << 2)),
        (0x10, 1),
        (0x08, 1),
    ] {
        write(sys, 0x1800_0000 + offset, value);
    }
}

fn transfer(sys: &mut Rp2040System, byte: u8) {
    write(sys, 0x1800_0060, byte.into());
    sys.current_tick.0 += 1000;
    let _ = sysctrl::read_timed(
        &mut sys.periph,
        &mut sys.bus,
        0x1800_0060,
        sys.current_tick.0,
    );
}

fn modify_flash(sys: &mut Rp2040System, command: u8, data: &[u8], step: bool) {
    write(sys, 0x1800_0008, 0);
    if step {
        sys.core0.cpu.pc = SRAM;
        sys.step_one();
    }
    write(sys, 0x1800_0000, 7 << 16);
    write(sys, 0x1800_00f4, 0);
    write(sys, 0x1800_0008, 1);
    transfer(sys, 0x06);
    assert!(sys.periph.qspi.flash.write_enabled());
    // Hold CS low across separately timed bytes.
    write(sys, 0x4001_800c, 2 << 8);
    for byte in [command, 0, 0x10, 0] {
        transfer(sys, byte);
    }
    for &byte in data {
        transfer(sys, byte);
        if step {
            sys.step_one();
        }
    }
    write(sys, 0x4001_800c, 0);
    write(sys, 0x1800_0008, 0);
    enable_xip(sys);
}

#[test]
fn ssi_page_program_preserves_cached_sram() {
    let mut sys = rom_system();
    enable_xip(&mut sys);
    sys.core0.cpu.pc = SRAM;
    sys.step_one();
    let before = sys.code_cache_flushes();
    modify_flash(&mut sys, 0x02, &[0x55; 256], true);
    sys.step_one();
    assert_eq!(&sys.bus.flash().as_slice()[0x1000..0x1100], &[0x55; 256]);
    assert_eq!(sys.code_cache_flushes() - before, 1);
    assert!(sys.core0.as_parts_mut().2.lookup(SRAM).is_some());
}

#[test]
fn ssi_page_program_invalidates_executed_xip_instruction() {
    for step in [false, true] {
        let mut sys = rom_system();
        let pc = XIP + 0x1000;
        sys.load_flash_bytes(pc, &[0x00, 0xbf]).unwrap();
        enable_xip(&mut sys);
        sys.core0.cpu.pc = pc;
        sys.step_one();
        assert!(sys.core0.as_parts_mut().2.lookup(pc).is_some());
        modify_flash(&mut sys, 0x02, &[0, 0xaf], step);
        // RP2040 §2.6.3.2. The old NOP stays visible until flush.
        sys.core0.cpu.pc = pc;
        sys.core0.cpu.r[7] = 123;
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[7], 123);
        write(&mut sys, 0x14000004, 1);
        sys.current_tick.0 += 1025;
        sys.core0.cpu.pc = pc;
        sys.step_one();
        assert_eq!(sys.core0.cpu.r[7], sys.core0.cpu.sp_main);
    }
}

#[test]
fn ssi_sector_erase_invalidates_executed_xip_instruction() {
    for step in [false, true] {
        let mut sys = rom_system();
        // Erasing only the second half of BL changes its offset from 0 to 4094.
        let pc = XIP + 0xffe;
        sys.load_flash_bytes(pc, &[0x00, 0xf0, 0x00, 0xf8]).unwrap();
        enable_xip(&mut sys);
        sys.core0.cpu.pc = pc;
        sys.step_one();
        assert_eq!(sys.core0.cpu.pc, pc + 4);
        assert!(sys.core0.as_parts_mut().2.lookup(pc).is_some());
        modify_flash(&mut sys, 0x20, &[], step);
        write(&mut sys, 0x10001000, 0);
        sys.core0.cpu.pc = pc;
        sys.step_one();
        assert_eq!(sys.core0.cpu.pc, pc + 4 + 4094);
    }
}

#[test]
fn mapped_flash_modification_flushes_both_cores() {
    let mut sys = rom_system();
    enable_xip(&mut sys);
    sys.flush_dirty();
    for core in [&mut sys.core0, &mut sys.core1] {
        core.as_parts_mut().2.insert(XIP, DecodedInsn::Nop, 2);
    }
    sys.bus.mark_flash_modified();
    sys.core0.cpu.pc = SRAM + 64;
    sys.step_one();
    for core in [&mut sys.core0, &mut sys.core1] {
        assert!(core.as_parts_mut().2.lookup(XIP).is_none());
    }
}

#[test]
fn snapshot_keeps_rom_identity_and_flash_protocol_state() {
    let mut sys = rom_system();
    let hash = match sys.boot_mode() {
        BootMode::RomFlash(rom) => rom.sha256_hex().to_owned(),
        BootMode::DirectElf => unreachable!(),
    };
    let mut data = [0xff];
    let lines = mimop::components::spi_nor::LineLevels::default();
    sys.periph.qspi.flash.set_selected(true, &mut data);
    sys.periph.qspi.flash.shift(0x06, 8, 1, lines, &mut data);
    sys.periph.qspi.flash.set_selected(false, &mut data);
    let mut snapshots = crate::snapshot::SnapshotRecorder::new();
    snapshots.capture(&sys, "flash");
    assert_eq!(snapshots[0].boot_rom_sha256.as_deref(), Some(hash.as_str()));
    assert_eq!(snapshots[0].qspi.flash, sys.periph.qspi.flash);
    assert!(snapshots[0].qspi.flash.write_enabled());
}

/// RP2040 §2.6.3.2. Reset invalidates the tags. The selected model stays in force.
#[test]
fn reset_keeps_exact_lookup_and_reopens_flushed_direct_flash() {
    use mimop::debug::DebugTarget;
    let mut sys = Rp2040System::new();
    sys.configure_xip_cache(true, true);
    sys.reset();
    assert!(sys.periph.qspi.exact());
    assert_eq!(sys.bus.xip().size(), 0);
    sys.run_pin_reset();
    assert_eq!(sys.bus.xip().size(), 0);
    sys.configure_xip_cache(false, false);
    assert_ne!(sys.bus.xip().size(), 0);
}

/// RP2040 §2.6.3.1–2 and Table 157. An outstanding flush holds the issuing core.
#[test]
fn flush_stalls_and_resumes_across_batches() {
    fn make() -> Rp2040System {
        let mut s = Rp2040System::new();
        s.bus
            .sram_mut()
            .load(0x20000000, &[0x08, 0x68, 1, 0x32, 0xfd, 0xe7]);
        s.core0.cpu.pc = 0x20000000;
        s.core0.cpu.r[1] = 0x14000004;
        write(&mut s, 0x14000004, 1);
        s
    }
    let mut a = make();
    let mut b = make();
    let mut seed = 77u32;
    while a.current_tick.0 < 1100 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(a.current_tick.0 + 1 + u64::from(seed >> 27));
        a.run_until(end);
        while b.current_tick < end {
            b.step_one().unwrap();
        }
        assert_eq!(a.core0.cpu.r, b.core0.cpu.r);
        assert_eq!(a.current_tick, b.current_tick);
        if end.0 <= 1025 {
            assert_eq!(a.core0.cpu.r[2], 0);
        }
    }
    assert!(a.core0.cpu.r[2] > 0);
}

/// RP2040 §§2.6.3.1–3, 4.10.3. One 03h line fill, then a hit in the same line.
#[test]
fn exact_instruction_miss_then_hit() {
    let mut s = Rp2040System::new();
    s.load_flash_bytes(XIP, &[1, 0x30, 0xfd, 0xe7]).unwrap();
    enable_xip(&mut s);
    s.configure_xip_cache(true, false);
    s.core0.cpu.pc = XIP;
    s.run_until(Tick(192));
    assert_eq!(s.periph.qspi.counter(16), 1);
    assert_eq!(s.periph.qspi.counter(12), 0);
    s.step_one().unwrap();
    assert_eq!(s.periph.qspi.counter(16), 2);
    assert_eq!(s.periph.qspi.counter(12), 1);
    assert_eq!(s.core0.cpu.pc, XIP);
    write(&mut s, 0x14000000, 0);
    assert_eq!(
        s.periph.qspi.ram_word(0x15000000).unwrap(),
        &[1, 0x30, 0xfd, 0xe7]
    );
}

/// RP2040 §2.6.3.1. A read immediately following a cache RAM write takes an extra cycle.
#[test]
fn cache_ram_turnaround() {
    let mut s = Rp2040System::new();
    write(&mut s, 0x14000000, 0);
    s.bus.sram_mut().load(SRAM, &[8, 0x60, 10, 0x68, 1, 0x33]);
    s.core0.cpu.pc = SRAM;
    s.core0.cpu.r[0] = 42;
    s.core0.cpu.r[1] = 0x15000000;
    s.run_until(Tick(3));
    assert_eq!(s.core0.cpu.r[2], 42);
    assert_eq!(s.core0.cpu.r[3], 0);
    s.step_one().unwrap();
    assert_eq!(s.core0.cpu.r[3], 1);
}

/// RP2040 §§2.5.2, 2.6.3, 4.10.10. A second DMA read waits for the SSI miss.
#[test]
fn dma_wait_survives_restore() {
    let mut s = Rp2040System::new();
    s.load_flash_bytes(XIP, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    enable_xip(&mut s);
    s.configure_xip_cache(true, false);
    s.bus.sram_mut().load(SRAM, &[0xfe, 0xe7]);
    s.core0.cpu.pc = SRAM;
    for (off, v) in [
        (0, XIP),
        (4, SRAM + 16),
        (8, 2),
        (12, 1 | 8 | 16 | 32 | (63 << 15)),
    ] {
        s.dma.write_reg(off, v, WriteKind::Normal);
    }
    s.run_until(Tick(40));
    assert_eq!(s.periph.qspi.counter(16), 1);
    let mut copy = Rp2040System::new();
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    copy.run_until(Tick(194));
    while s.current_tick.0 < 194 {
        s.step_one().unwrap();
    }
    for sys in [&mut s, &mut copy] {
        assert_eq!(sys.periph.qspi.counter(16), 2);
        assert_eq!(sys.bus.sram().read32(SRAM + 20), Some(0x08070605));
    }
}

// RP2040 §2.14. USBCTRL reset must leave the ROM instruction stream running.
#[test]
fn rom_can_assert_usb_reset() {
    let mut sys = rom_system();
    write(&mut sys, 0x4000_c000, 0);
    write(&mut sys, 0x4000_c000, 1 << 24);
    sys.handle_step_effects(sys.effects.cpu_flags);
    assert!(!sys.is_halted());
    assert_eq!(sys.periph.resets.read(8) & (1 << 24), 0);
}
