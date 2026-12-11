use super::*;

fn test_bus<'a>(sys: &'a mut Rp2350System, effects: &'a mut BusEffects) -> SystemBus<'a> {
    SystemBus {
        bus: &mut sys.bus,
        periph: &mut sys.periph,
        dma: &mut sys.dma,
        monitor: &mut sys.global_monitor,
        tick: sys.current_tick,
        local: CoreBusBinding {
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
    use essiun_core::bus::BusAccessor;

    let mut sys = Rp2350System::new();
    sys.periph.sysctrl.rom.enable();
    sys.periph.sysctrl.rom.otp.preload_row(0, 0x12ab_cdef);
    sys.periph.sysctrl.rom.otp.preload_row(1, 0x3456_789a);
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
    use essiun_core::bus::BusAccessor;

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
        let glitch = 0x4015_8000;
        bus.write32(&(), glitch, 0).unwrap();
        bus.write32(&(), glitch + 0x2000, 3).unwrap();
        assert_eq!(bus.read32(&(), glitch).unwrap(), 3);
        bus.write32(&(), glitch + 0x1000, 1).unwrap();
        assert_eq!(bus.read32(&(), glitch).unwrap(), 2);
        bus.write32(&(), glitch + 0x3000, 2).unwrap();
        assert_eq!(bus.read32(&(), glitch).unwrap(), 0);
        for base in [0x4013_0000, 0x4013_4000, 0x4013_8000, 0x4013_c000] {
            for offset in (0..0x4000u32).step_by(4) {
                let address = base + offset;
                assert!(bus.read32(&(), address).is_ok(), "{address:#010x}");
                assert!(
                    bus.write32(&(), address, 0x1234_5678).is_ok(),
                    "{address:#010x}"
                );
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

    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let rom = bootrom::BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let stepping = match rom.version() {
        2 => essiun_rp_common::errata::Rp2350Stepping::A2,
        3 => essiun_rp_common::errata::Rp2350Stepping::A3,
        4 => essiun_rp_common::errata::Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = crate::errata::ChipVariant::new(
        essiun_rp_common::errata::Stepping::Rp2350(stepping),
        essiun_rp_common::errata::Package::Qfn60,
    )
    .unwrap();
    let mut sys = Rp2350System::with_errata(crate::errata::ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(bootrom::BootMode::RomFlash(rom)).unwrap();
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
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
