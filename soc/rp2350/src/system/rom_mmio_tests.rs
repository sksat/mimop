use super::*;

fn test_bus<'a>(sys: &'a mut Rp2350System, effects: &'a mut BusEffects) -> SystemBus<'a> {
    SystemBus {
        bus: &mut sys.bus,
        periph: &mut sys.periph,
        dma: &mut sys.dma,
        monitor: &mut sys.global_monitor,
        tick: sys.current_tick,
        local: CoreBusBinding {
            arm_privileged: Some(true),
            nvic: &mut sys.nvic0,
            scs: &mut sys.scs0,
            irq_mask: crate::nvic::IrqMask::default(),
            core_id: 0,
        },
        effects,
    }
}

#[test]
fn otp_data_apertures_read_rows_at_bus_width() {
    use mimop::bus::BusAccessor;

    let mut sys = Rp2350System::new();
    sys.periph.sysctrl.rom.start_rom_boot();
    sys.periph.sysctrl.rom.otp.preload_row(0, 0x18cdef);
    sys.periph.sysctrl.rom.otp.preload_row(1, 0x3789a);
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);

    for base in [0x4013_0000, 0x4013_8000] {
        assert_eq!(bus.read16(&(), base), Ok(0xcdef));
        assert_eq!(bus.read16(&(), base + 2), Ok(0x789a));
        assert_eq!(bus.read8(&(), base + 3), Ok(0x78));
        assert_eq!(bus.read32(&(), base), Ok(0x789a_cdef));
    }
    assert_eq!(bus.read16(&(), 0x4013_4004), Ok(0x789a));
}

#[test]
fn rom_flash_mmio_pages_respect_register_boundaries() {
    use mimop::bus::BusAccessor;

    fn sweep(bus: &mut dyn BusAccessor<()>, policy: MmioPolicy) {
        let pages = [
            (0x4006_0000, 0xe8),
            (0x4010_0000, 0xec),
            (0x400f_0000, 0x1e8),
            (0x400f_8000, 0x24),
            (0x4012_0000, 0x170),
            (0x400e_8000, 0x24),
            (0x4015_8000, 0x14),
        ];
        for base in [0x4013_0000, 0x4013_4000, 0x4013_8000, 0x4013_c000] {
            for offset in (0..0x4000u32).step_by(4) {
                let address = base + offset;
                // §13.1.1. Page locks have no ECC, which a guarded read insists on.
                let guarded_lock = base == 0x4013_8000 && offset & 0x1fff >= 0x1f00;
                if !guarded_lock {
                    assert!(bus.read32(&(), address).is_ok(), "{address:#010x}");
                }
                assert_eq!(
                    bus.write32(&(), address, 0x1234_5678),
                    Err(BusError::Refused { address })
                );
            }
        }
        // Before the sweep, which locks the glitch detector and OTP pages.
        let glitch = 0x4015_8000;
        bus.write32(&(), glitch, 0).unwrap();
        bus.write32(&(), glitch + 0x2000, 3).unwrap();
        assert_eq!(bus.read32(&(), glitch).unwrap(), 3);
        bus.write32(&(), glitch + 0x1000, 1).unwrap();
        assert_eq!(bus.read32(&(), glitch).unwrap(), 2);
        bus.write32(&(), glitch + 0x3000, 2).unwrap();
        assert_eq!(bus.read32(&(), glitch).unwrap(), 0);
        for (base, last) in pages {
            for alias in 0..4u32 {
                for offset in (0..0x1000u32).step_by(4) {
                    let address = base + alias * 0x1000 + offset;
                    let defined = match base {
                        0x400f_0000 => {
                            (0x100..=0x138).contains(&offset)
                                || matches!(offset, 0x140 | 0x1b4..=0x1c0 | 0x1e0..=0x1e8)
                        }
                        0x4012_0000 => offset <= 0x12c || (0x134..=0x170).contains(&offset),
                        _ => offset <= last,
                    };
                    let read = bus.read32(&(), address);
                    let write = bus.write32(&(), address, 0x1234_5678);
                    if defined || policy == MmioPolicy::Lenient {
                        assert!(read.is_ok(), "{policy:?} read {address:#010x}: {read:?}");
                        assert!(write.is_ok(), "{policy:?} write {address:#010x}: {write:?}");
                        if !defined {
                            let expected = if alias.is_multiple_of(2) {
                                0x1234_5678
                            } else {
                                0
                            };
                            assert_eq!(bus.read32(&(), address), Ok(expected));
                        }
                    } else {
                        assert!(
                            matches!(read, Err(BusError::Unmapped { .. })),
                            "read {address:#010x}: {read:?}"
                        );
                        assert!(
                            matches!(write, Err(BusError::Unmapped { .. })),
                            "write {address:#010x}: {write:?}"
                        );
                    }
                }
            }
        }
        for base in [0x400c_8000, 0x400d_0000] {
            for alias in 0..4u32 {
                for offset in (0..0x1000u32).step_by(4) {
                    let address = base + alias * 0x1000 + offset;
                    let reserved = if base == 0x400c_8000 {
                        offset > 0x1c
                    } else {
                        offset > 0x50
                    };
                    if reserved {
                        assert_eq!(bus.read32(&(), address), Ok(0), "{address:#010x}");
                    } else {
                        assert!(bus.read32(&(), address).is_ok(), "{address:#010x}");
                    }
                    let value = if reserved { u32::MAX } else { 0 };
                    assert!(bus.write32(&(), address, value).is_ok(), "{address:#010x}");
                    if reserved {
                        assert_eq!(bus.read32(&(), address), Ok(0), "{address:#010x}");
                    }
                }
            }
        }
        for (base, end) in [(0xe002_ed90, 0x40), (0xe000_edd0, 0x30)] {
            for offset in (0..end).step_by(4) {
                let address = base + offset;
                assert!(bus.read32(&(), address).is_ok(), "{address:#010x}");
                assert!(
                    bus.write32(&(), address, 0xffff_ffff).is_ok(),
                    "{address:#010x}"
                );
            }
        }
        assert_eq!(bus.read32(&(), 0xe002_ed98), Ok(7));
        assert_eq!(bus.read32(&(), 0xe000_edd8), Ok(7));
    }

    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let rom = bootrom::BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let stepping = match rom.version() {
        2 => "A2",
        3 => "A3",
        4 => "A4",
        _ => panic!("unsupported ROM version"),
    };
    let variant = crate::errata::REGISTRY.variant(stepping, "QFN60").unwrap();
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let errata = crate::errata::ErrataConfig::new(variant);
        let mut sys = Rp2350System::with_errata(errata).unwrap();
        sys.set_boot_mode(bootrom::BootMode::RomFlash(rom.clone()))
            .unwrap();
        sys.set_mmio_policy(policy);
        let mut effects = BusEffects::default();
        let mut store = LenientMmio::default();
        let bus = test_bus(&mut sys, &mut effects);
        if policy == MmioPolicy::Strict {
            let mut bus = bus;
            sweep(&mut bus, policy);
        } else {
            let mut bus = LenientBus::new(
                bus,
                &mut store,
                0x2000_0000,
                0,
                RpPolicy {
                    lookup: crate::silicon_map::slave_for_address,
                    exclusive_write_success: false,
                },
            );
            sweep(&mut bus, policy);
        }
    }
}

#[test]
fn direct_elf_shared_bus_routes_hazard3_and_samples_bootsel() {
    use mimop::bus::BusAccessor;
    let mut sys = Rp2350System::with_arch(ArchSel {
        core0: Arch::RiscV,
        core1: Arch::RiscV,
    });
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    bus.write32(&(), 0x400e_b01c, 1 << 24).unwrap();
    assert_eq!(bus.read32(&(), 0x400e_801c), Ok(0x8001_1000));
    bus.write32(&(), 0x4010_001c, 0x5afe_00a1).unwrap();
    assert_eq!(bus.read32(&(), 0x4010_001c), Ok(0xa1));
    assert_ne!(bus.read32(&(), 0xd000_0008).unwrap() & (1 << 27), 0);
    assert_ne!(sys.periph.sio_debug_read(0, 8) & (1 << 27), 0);
    // RP2350 Table 1432. The pad changes before the synchronized SIO input.
    sys.set_bootsel(true);
    let mut bus = test_bus(&mut sys, &mut effects);
    assert_ne!(bus.read32(&(), 0xd000_0008).unwrap() & (1 << 27), 0);
    bus.write32(&(), 0x4000_8008, 1 << 27).unwrap();
    assert_eq!(sys.periph.sio_debug_read(0, 8) & (1 << 27), 0);
    assert_eq!(
        test_bus(&mut sys, &mut effects)
            .read32(&(), 0xd000_0008)
            .unwrap()
            & (1 << 27),
        0
    );
}

#[test]
fn direct_elf_state_and_reset_domains() {
    use mimop::{bus::BusAccessor, state::SaveState};
    let mut sys = Rp2350System::new();
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    let crypto = (1 << 17) | (1 << 25);
    bus.write32(&(), 0x4002_3000, crypto).unwrap();
    for (addr, value) in [
        (0x4006_0014, 0xacce_0001),
        (0x4010_001c, 0x5afe_00a1),
        (0x4010_00b0, 42),
        (0x400f_8000, 1),
        (0x4012_0000, 1),
        (0x400e_8000, 0x00d1_eaa0),
        (0x4015_8000, 0),
        (0x400f_0130, 1),
        (0x400f_0138, 14),
        (0x400f_012c, 1),
    ] {
        bus.write32(&(), addr, value).unwrap();
    }
    sys.current_tick.0 += 192;
    let mut bus = test_bus(&mut sys, &mut effects);
    let first = bus.read32(&(), 0x400f_0114).unwrap();
    assert_ne!(first, 0);
    assert!(sys.leniencies().contains(&Leniency::DeterministicTrng));
    sys.periph.sysctrl.rom.otp.preload_row(0, 123);
    sys.periph.sysctrl.rom.take_pending_action();
    let mut restored = Rp2350System::new();
    restored.restore_state(&sys.save_state().unwrap()).unwrap();
    assert_eq!(restored.periph.sysctrl.rom, sys.periph.sysctrl.rom);
    assert!(restored.leniencies().contains(&Leniency::DeterministicTrng));
    let mut bus = test_bus(&mut restored, &mut effects);
    assert_eq!(bus.read32(&(), 0x400f_0114), Ok(first));
    assert_ne!(bus.read32(&(), 0x400f_8008).unwrap(), 0);
    bus.write32(&(), 0x4002_2000, crypto).unwrap();
    assert_eq!(bus.read32(&(), 0x400f_0114), Ok(0));
    assert_eq!(bus.read32(&(), 0x400f_8008), Ok(0));
    assert_eq!(bus.read32(&(), 0x4010_001c), Ok(0xa1));
    restored.apply_reset_domains(1 | 2 | 4 | (1 << 22), 0);
    let mut bus = test_bus(&mut restored, &mut effects);
    for (addr, expected) in [
        (0x4006_0014, 0xff),
        (0x4010_00b0, 42),
        // The factory locks page 0 against writing.
        (0x4012_0000, 5),
        (0x4013_0000, 123),
        (0x400e_801c, 0x8001_1000),
        (0x4015_8000, 0x5bad),
    ] {
        assert_eq!(bus.read32(&(), addr), Ok(expected), "{addr:#x}");
    }
}

#[test]
fn direct_elf_proc1_release_returns_to_fifo_boot() {
    use mimop::bus::BusAccessor;
    let mut sys = Rp2350System::new();
    sys.core1_running = true;
    for address in [0x4001_a004, 0x4001_b004] {
        let mut effects = BusEffects::default();
        test_bus(&mut sys, &mut effects)
            .write32(&(), address, 1 << 24)
            .unwrap();
        sys.handle_deferred_side_effects(0, effects.deferred, false);
        assert!(!sys.core1_running);
        sys.periph.sio.fifo.push_rx(1, 0);
        sys.handle_fifo_event(0, 1);
        assert_eq!(
            sys.periph.sio.fifo.pop_back_rx(0),
            (address == 0x4001_b004).then_some(0)
        );
    }
}

#[test]
fn ictr_reports_52_irqs_read_only_in_both_views() {
    use mimop::bus::BusAccessor;
    let mut sys = Rp2350System::new();
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    for address in [0xe000_e004, 0xe002_e004] {
        assert_eq!(bus.read32(&(), address), Ok(1));
        bus.write32(&(), address, u32::MAX).unwrap();
        assert_eq!(bus.read32(&(), address), Ok(1));
    }
}

// RP2350 §11.5.4.1, §11.7. Diagnose prohibited settings before changing the SM.
#[test]
fn invalid_pio_configurations_reach_the_bus_error_path() {
    use mimop::bus::BusAccessor;
    let mut sys = Rp2350System::new();
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    for (reg, value) in [
        (0xc8, 0x100),
        (0xd0, 0x14000),
        (0xdc, 6 << 26),
        (0xdc, 33 << 20),
        (0xdc, 6 << 29),
    ] {
        let addr = PIO0_BASE + reg;
        let old = bus.read32(&(), addr).unwrap();
        assert!(bus.write32(&(), addr, value).is_err());
        assert_eq!(bus.read32(&(), addr).unwrap(), old);
    }
}

// RP2350 §13.1.1, §13.6 and D.7.2. Double-bit errors are uncorrectable.
#[test]
fn e17_guarded_pair() {
    use crate::errata::*;
    for rev in REGISTRY.revisions {
        for on in [true, false] {
            let c = ErrataConfig::new(REGISTRY.variant(rev, "QFN60").unwrap()).with_override(
                "RP2350-E17",
                if on {
                    Override::ForceOn
                } else {
                    Override::ForceOff
                },
            );
            let mut sys = Rp2350System::with_errata(c).unwrap();
            sys.periph.sysctrl.rom.otp.preload_row(0, 1);
            sys.periph.sysctrl.rom.otp.preload_row(1, 3);
            let mut effects = BusEffects::default();
            let mut b = test_bus(&mut sys, &mut effects);
            let base = 0x40138000;
            assert_eq!(b.read16(&(), base).is_err(), on);
            if !on {
                assert_eq!(b.read16(&(), base), Ok(0));
            }
            assert!(b.read16(&(), base + 2).is_err());
            assert!(b.read32(&(), base).is_err());
            assert_eq!(b.read32(&(), base + 0x4004), Ok(3));
        }
    }
}

// RP2350 D.7.3, §13.5.2 and table 1450. The lock-word midpoint switches key pages.
#[test]
fn e28_key_page() {
    use crate::errata::*;
    for on in [false, true] {
        for page in [31u32, 32] {
            let mut s =
                Rp2350System::with_errata(ErrataConfig::new(REGISTRY.default).with_override(
                    "RP2350-E28",
                    if on {
                        Override::ForceOn
                    } else {
                        Override::ForceOff
                    },
                ))
                .unwrap();
            let key_page = 62 + page / 32;
            let row = 0xf80 + page * 2;
            let otp = &mut s.periph.sysctrl.rom.otp;
            otp.preload_row((0xf80 + 2 * key_page) as u16, 0x484848);
            otp.preload_row(0xf79, 0x010101);
            otp.preload_row(0xf48, 0x1effff);
            let mut effects = BusEffects::default();
            let mut b = test_bus(&mut s, &mut effects);
            let addr = 0x40134000 + 4 * row;
            assert_eq!(b.read32(&(), addr), Ok(if on { u32::MAX } else { 0 }));
            assert_eq!(b.read32(&(), addr + 0x8000).is_err(), on);
            b.write32(&(), 0x40120138, 0xffff).unwrap();
            assert_eq!(b.read32(&(), 0x40120138), Ok(0));
            assert_eq!(b.read32(&(), addr), Ok(0));
        }
    }
}

// RP2350 §13.9, INTE. Programming takes time, and its end raises OTP_IRQ.
#[test]
fn otp_programming_ends_with_an_interrupt() {
    use mimop::bus::BusAccessor;
    const OTP: u32 = 0x4012_0000;
    fn write(sys: &mut Rp2350System, off: u32, value: u32) {
        let mut effects = BusEffects::default();
        test_bus(sys, &mut effects)
            .write32(&(), OTP + off, value)
            .unwrap();
    }
    fn instruction(sys: &mut Rp2350System, word: u32) {
        write(sys, 0x100, 1 << 30 | 1 << 29 | word);
        while sys.periph.sysctrl.rom.otp.busy() {
            sys.step_one();
        }
    }
    let mut ends = Vec::new();
    for batch in [1, 7, 1000] {
        let mut sys = Rp2350System::new();
        sys.bus.sram_mut().load(0x2000_0000, &[0xfe, 0xe7]);
        let CpuCore::Arm(cpu) = &mut sys.core0 else {
            panic!("Arm core required")
        };
        cpu.reg.set_pc(0x2000_0000);
        write(&mut sys, 0x168, 1);
        write(&mut sys, 0x128, 0);
        for [target, register, value] in [
            [0x02, 0x3a, 1],
            [0x3a, 0x3c, 0x0a],
            [0x02, 0x3c, 0x00],
            [0x02, 0x3d, 0x04],
            [0x02, 0x00, 0x5a],
            [0x02, 0x01, 0xa5],
            [0x02, 0x20, 0x3c],
        ] {
            let command = 0xc0 | register;
            instruction(&mut sys, 1 << 28 | target << 16 | command << 8 | value);
        }
        let start = sys.time().0;
        write(&mut sys, 0x100, 1 << 30 | 1 << 29 | 0x3a << 16 | 1 << 8);
        assert!(!sys.nvic0.is_pending(38));
        while !sys.nvic0.is_pending(38) {
            assert!(sys.time().0 < start + 20_000, "no interrupt");
            sys.run_until(Tick(sys.time().0 + batch));
        }
        ends.push((sys.time().0 - start) / 1000);
        write(&mut sys, 0x128, 1);
        let mut effects = BusEffects::default();
        let row = test_bus(&mut sys, &mut effects).read32(&(), 0x4013_4000 + 4 * 0x400);
        assert_eq!(row, Ok(0x3c_a55a));
    }
    assert_eq!(ends[0], ends[1]);
    assert!(ends[0] >= 7 && ends[2] <= ends[0] + 1, "{ends:?}");
}

// RP2350 §§10.6.2, 13.1.2. The lock of a page has one field for each security state.
#[test]
fn forced_nonsecure_core_obeys_the_nonsecure_otp_lock() {
    use mimop::bus::BusAccessor;
    let mut sys = Rp2350System::new();
    sys.periph.sysctrl.rom.otp.preload_row(0x400, 0x1234);
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    let row = 0x4013_4000 + 4 * 0x400;
    // ACCESSCTRL OTP open to every master, then SW_LOCK16 inaccessible to Non-secure.
    bus.write32(&(), 0x4006_00ac, 0xacce_00ff).unwrap();
    bus.write32(&(), 0x4012_0040, 0b1100).unwrap();
    bus.write32(&(), 0x4006_0004, 0xacce_0002).unwrap();
    assert_eq!(bus.read32(&(), row), Ok(0x1234));
    bus.local.core_id = 1;
    assert_eq!(bus.read32(&(), row), Ok(u32::MAX));
    let guarded = row + 0x8000;
    let refused = Err(BusError::Refused { address: guarded });
    assert_eq!(bus.read32(&(), guarded), refused);
}
