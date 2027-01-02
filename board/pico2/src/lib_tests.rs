#[cfg(test)]
mod tests {
    use super::*;
    use mimop::board::{BoardDebug, BoardInput, BoardSignals};

    #[test]
    fn load_reset_preserves_variant_and_override() {
        use mimop_rp_common::errata::{ErrataConfig, Override};
        let variant =
            mimop_rp2350::errata::REGISTRY.variant("A2", "QFN60").unwrap();
        let mut board = Pico2::with_errata(
            ErrataConfig::new(variant).with_override("RP2350-E8", Override::ForceOff),
        )
        .unwrap();
        board.system.step_one();
        let _ = Board::load_elf(&mut board, &[]);
        // Tick 0 proves the SoC was rebuilt rather than kept as constructed.
        assert_eq!(board.system.current_tick(), Tick(0));
        assert_eq!(board.system.periph.sysctrl.sysinfo.read(0), 0x2000_4927);
        assert_eq!(board.system.bus.rom().read8(0x13), Some(2));
        assert!(!board.system.errata().has(mimop_rp2350::errata::RP2350_E8));
        assert_eq!(board.system.errata_config().variant, variant);
    }

    #[test]
    fn pico2_default_state() {
        let sys = Pico2::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
    }

    #[test]
    fn pico2_gpio_snapshot_48_pins() {
        let sys = Pico2::new();
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
    }

    #[test]
    fn pico2_gpio_snapshot_separates_lo_and_hi_banks() {
        // The u64 snapshot must slice lo (GPIO0-31) and hi
        // (GPIO32-47) into their canonical bit positions so the frontend
        // can `(output & (1 << gpio))` uniformly across banks.
        let mut sys = Pico2::new();
        sys.system.resolved_gpio.set_out(1 << 25); // GPIO25 (LED)
        sys.system.resolved_gpio.set_oe(1 << 25);
        sys.system.resolved_gpio_hi.set_out(1 << 0); // hi bit 0 → GPIO32
        sys.system.resolved_gpio_hi.set_oe(1 << 0);
        let snap = sys.gpio_output_state();
        assert_eq!(snap.output & (1u64 << 25), 1u64 << 25, "GPIO25 lo bank");
        assert_eq!(snap.output & (1u64 << 32), 1u64 << 32, "GPIO32 hi bank");
        assert_eq!(snap.output_enable & (1u64 << 25), 1u64 << 25);
        assert_eq!(snap.output_enable & (1u64 << 32), 1u64 << 32);
    }

    #[test]
    fn pico2_uart_drain() {
        let mut sys = Pico2::new();
        sys.system.periph.uart0.inject_rx(b'A');
        sys.push_uart_rx(1, b'B');
        // RX injection doesn't affect TX drain
        assert!(sys.drain_uart_tx(0).is_empty());
        assert!(sys.drain_uart_tx(1).is_empty());
    }

    #[test]
    fn pico2_elf_not_yet() {
        let mut sys = Pico2::new();
        assert!(sys.load_elf(&[]).is_err());
    }

    #[test]
    fn pico2_cpu_registers_exposes_real_arm_schema() {
        use mimop::board::{BoardDebug, RegValue};
        let mut sys = Pico2::new();
        // Seed a few core/FPU registers so we can verify bit-exact pass-through.
        if let mimop_rp2350::system::CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.r[0] = 0x1234_5678;
            state.reg.set_sp_main(0x2004_0000);
            state.reg.set_pc(0x2000_1000);
            state.reg.primask = true;
            state.reg.basepri = 0xC0;
            state.reg.s[0] = 0x1234_5678;
            state.reg.s[31] = 0xCAFE_BABE;
            state.reg.fpscr = 0xDEAD_BEEF;
        }

        let regs = sys.cpu_registers();
        // arch_name must be distinct from the RP2040 Cortex-M0+ "ARM".
        assert_eq!(regs.arch_name(), "ARMv8-M");
        assert_eq!(regs.get("r0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("R0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("sp"), Some(RegValue::U32(0x2004_0000)));
        assert_eq!(regs.get("pc"), Some(RegValue::U32(0x2000_1000)));
        assert!(regs.get("xpsr").is_some());
        assert_eq!(regs.get("primask"), Some(RegValue::U32(1)));
        assert_eq!(regs.get("basepri"), Some(RegValue::U32(0xC0)));
        assert_eq!(regs.get("faultmask"), Some(RegValue::U32(0)));
        assert_eq!(regs.get("control"), Some(RegValue::U32(0)));
        assert_eq!(regs.get("s0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("s31"), Some(RegValue::U32(0xCAFE_BABE)));
        assert_eq!(regs.get("fpscr"), Some(RegValue::U32(0xDEAD_BEEF)));
        assert_eq!(regs.get("not-a-reg"), None);

        let names: Vec<&'static str> = regs.iter_entries().iter().map(|e| e.name).collect();
        assert!(names.contains(&"s0"));
        assert!(names.contains(&"s31"));
        assert!(names.contains(&"fpscr"));
        assert!(names.contains(&"primask"));
        // 13 GPRs + sp/lr/pc/xpsr + 4 masks + it_state + 32 FPU + fpscr = 55
        assert_eq!(names.len(), 55);
    }

    #[test]
    fn pico2_cpu_registers_riscv_core0() {
        use mimop_rp2350::system::{Arch, ArchSel};
        let sys = Pico2::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        let regs = sys.cpu_registers();
        assert_eq!(regs.arch_name(), "RISC-V Hazard3");
        assert!(regs.get("r0").is_none());
        assert!(regs.get("a0").is_some());
    }

    #[test]
    fn rtt_capability_is_wired_and_round_trips_sram() {
        use mimop::board::Board;
        use mimop::rtt_poller::RttScanRange;
        let mut sys = Pico2::new();
        let cap = sys
            .rtt_capability()
            .expect("UI-4: Pico2 must surface an RTT capability");

        // The window travels with the accessor, so a board
        // cannot advertise memory access without the matching geometry.
        assert_eq!(cap.scan_range, RttScanRange::rp2350());

        let addr = 0x2000_2000u32;
        let payload: &[u8] = b"defmt-cb";
        assert_eq!(cap.memory.write_memory(addr, payload), payload.len());
        let mut buf = [0u8; 8];
        assert_eq!(cap.memory.read_memory(addr, &mut buf), payload.len());
        assert_eq!(&buf, payload);
    }

    #[test]
    fn rtt_capability_covers_the_full_rp2350_sram() {
        // Regression: the advertised window must reach the upper SRAM half
        // (0x2004_0000+), not stop at the RP2040-shaped 264 KB boundary.
        use mimop::board::Board;
        let mut sys = Pico2::new();
        let range = sys
            .rtt_capability()
            .map(|cap| cap.scan_range)
            .expect("Pico2 advertises RTT");
        assert_eq!(range.sram_base, 0x2000_0000);
        assert_eq!(range.sram_size, 520 * 1024);
        assert!(range.sram_base + range.sram_size > 0x2004_2000);
    }

    #[test]
    fn rtt_capability_callable_through_board_system_trait_object() {
        // The web bridge / CLI hold a `&mut dyn Board`; protect
        // against any future inherent shadowing that would hide the trait
        // method from trait-object callers.
        use mimop::board::Board;
        let mut sys = Pico2::new();
        let board: &mut dyn Board = &mut sys;
        assert!(board.rtt_capability().is_some());
    }

    #[test]
    fn load_elf_preserves_arch_selection() {
        use mimop_rp2350::system::{Arch, CpuCore};
        let mut sys = Pico2::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        // Invalid ELF: load fails, but even the reset path must keep ArchSel.
        let _ = sys.load_elf(&[]);
        assert!(matches!(sys.system.core0, CpuCore::RiscV(_)));
        assert!(matches!(sys.system.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn fault_policy_is_selectable_and_survives_load_elf() {
        use mimop::board::{Board, FaultPolicy};
        let mut sys = Pico2::new();
        let board: &mut dyn Board = &mut sys;
        assert_eq!(board.fault_policy(), Some(FaultPolicy::Deliver));
        board
            .set_fault_policy(FaultPolicy::HaltBeforeDelivery)
            .unwrap();
        let _ = board.load_elf(&[]);
        assert_eq!(board.fault_policy(), Some(FaultPolicy::HaltBeforeDelivery));
        assert_eq!(sys.system.fault_policy(), FaultPolicy::HaltBeforeDelivery);
    }

    #[test]
    fn mmio_policy_is_selectable_and_survives_load_elf() {
        use mimop::board::{Board, MmioPolicy};
        let mut sys = Pico2::new();
        let board: &mut dyn Board = &mut sys;
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Strict));
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert!(board.lenient_mmio_warnings().is_empty());

        let _ = board.load_elf(&[]);
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Lenient));
        assert_eq!(sys.system.mmio_policy(), MmioPolicy::Lenient);
    }

    #[test]
    fn lockup_report_through_the_trait() {
        use mimop::board::Board;
        use mimop_rp2350::system::CpuCore;
        let mut sys = Pico2::new();
        // UDF in SRAM; VTOR = 0 (zeroed boot ROM): the escalated HardFault
        // enters vector 0 with T = 0 and locks up on INVSTATE.
        sys.system
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xDE00u16.to_le_bytes());
        if let CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.set_pc(0x2000_0000);
            state.reg.set_sp_main(0x2004_0000);
        }
        let board: &mut dyn Board = &mut sys;
        assert!(board.lockup_report().is_none());
        for _ in 0..4 {
            if !board.step_one() {
                break;
            }
        }
        assert!(board.is_halted());
        let r = board.lockup_report().expect("lockup report");
        assert_eq!(r.core, 0);
        assert_eq!(r.active_exception, 3);
        assert_eq!(r.active_name, "HardFault");
        assert_eq!(r.cause, "UsageFault(INVSTATE)");
        assert_eq!(r.pc, 0);
        assert_eq!(r.cfsr, (1 << 16) | (1 << 17), "UNDEFINSTR | INVSTATE");
        assert_eq!(r.hfsr, 1 << 30, "FORCED");
        assert_eq!((r.bfar, r.mmfar), (None, None));
        assert!(r.to_string().contains("core0 lockup in HardFault"), "{r}");
    }
}

#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn register_fault_capabilities_follow_core_architecture() {
        use mimop_rp2350::system::Arch;

        for (arch, expected_cores) in [
            (ArchSel::default(), vec![0, 1]),
            (
                ArchSel {
                    core0: Arch::RiscV,
                    core1: Arch::Arm,
                },
                vec![1],
            ),
            (
                ArchSel {
                    core0: Arch::Arm,
                    core1: Arch::RiscV,
                },
                vec![0],
            ),
            (
                ArchSel {
                    core0: Arch::RiscV,
                    core1: Arch::RiscV,
                },
                vec![],
            ),
        ] {
            let board = Pico2::with_arch(arch);
            let registers = board.fault_capabilities().registers;
            assert_eq!(
                registers.iter().map(|(core, _)| *core).collect::<Vec<_>>(),
                expected_cores
            );
            for (_, names) in registers {
                assert_eq!(names, mimop::fault::arm_register_names());
            }
        }
    }

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = Pico2::new();
        assert_eq!(board.input_capabilities().gpio_drive_mask, (1u64 << 30) - 1);
        assert_eq!(board.pin_by_name("GP30"), None);
        board.drive_gpio(2, Some(true)).unwrap();
        assert_eq!(
            board.external_gpio_drive(),
            GpioDrive { drive: 4, level: 4 }
        );
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, Some(false)).unwrap();
        assert_eq!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, None).unwrap();
        assert_eq!(board.external_gpio_drive(), GpioDrive::default());
        assert!(matches!(
            board.drive_gpio(30, Some(true)),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(board.external_gpio_drive(), GpioDrive::default());
        assert!(matches!(
            board.drive_gpio(48, Some(true)),
            Err(InputError::InvalidArgument(_))
        ));
        assert!(board.input_capabilities().reset);
        board.reset().unwrap();
    }

    #[test]
    fn aliases_and_uart_capabilities_match_board() {
        let board = Pico2::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "gpio2");
        assert_eq!(board.input_capabilities().paced_uart_ports, 3);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

#[cfg(test)]
mod board_io_detail_tests {
    use super::*;
    use mimop::board::Board;
    use mimop::board_io::{BoardInput, BoardSignals, InputError, UartParity};

    #[test]
    fn firmware_samples_host_input_after_synchronization() {
        let mut board = Pico2::new();
        let pc = 0x2000_0000;
        // RP2350 §9.7: enable GPIO2 input and release pad isolation first.
        let code = [0x601au16, 0x4801, 0x6801, 0x6801];
        for (i, instruction) in code.iter().enumerate() {
            board
                .soc_mut()
                .bus
                .sram_mut()
                .load(pc + (i as u32) * 2, &instruction.to_le_bytes());
        }
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + 8, &0xD000_0004u32.to_le_bytes());
        let mimop_rp2350::system::CpuCore::Arm(core) = &mut board.soc_mut().core0 else {
            unreachable!()
        };
        core.reg.set_pc(pc);
        core.reg.set_sp_main(0x2008_0000);
        core.reg.r[2] = 0x56;
        core.reg.r[3] = 0x4003_800c;
        Board::step_one(&mut board);
        board.drive_gpio(2, Some(true)).unwrap();
        Board::step_one(&mut board);
        Board::step_one(&mut board);
        Board::step_one(&mut board);
        let mimop_rp2350::system::CpuCore::Arm(core) = &board.soc().core0 else {
            unreachable!()
        };
        assert_ne!(core.reg.r[1] & 4, 0);
    }

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = Pico2::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = Board::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = Pico2::new();
        assert_eq!(board.uart_tx_line_config(0), None);
        board.soc_mut().periph.uart0.write(0x024, 26);
        board.soc_mut().periph.uart0.write(0x028, 3);
        board.soc_mut().periph.uart0.write(0x02c, 3 << 5);
        let tx = board.uart_tx_line_config(0).unwrap();
        assert_eq!(
            (tx.data_bits, tx.parity, tx.stop_bits),
            (8, UartParity::None, 1)
        );
        BoardInput::set_uart_rx_baud_override(&mut board, 0, Some(9600));
        let rx = board.uart_rx_line_config(0).unwrap();
        assert_eq!(rx.bit_ticks_den, 9600);
        assert_eq!(rx.bit_ticks_num, Board::sys_clk_hz(&board));
    }
    #[test]
    fn host_adc_shadow_survives_reload_and_rejects_invalid_input() {
        let mut board = Pico2::new();
        assert_eq!(board.input_capabilities().adc_channels, 0b1111);
        assert_eq!(board.host_adc_millivolts(0), None);
        board.set_adc_voltage(0, 1.650).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        for volts in [f64::NAN, -1.0, u32::MAX as f64 / 1000.0 + 1.0] {
            assert!(matches!(
                board.set_adc_voltage(0, volts),
                Err(InputError::InvalidArgument(_))
            ));
        }
        assert!(matches!(
            board.set_adc_voltage(4, 1.0),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        let _ = Board::load_elf(&mut board, &[]);
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        board.soc_mut().periph.adc_mut().write(Tick(0), 0, 1 | 4);
        board.soc_mut().periph.adc_mut().step(Tick(300));
        assert_eq!(
            board.soc_mut().periph.adc().debug_read(4),
            1650 * 4095 / 3300
        );
    }

    #[test]
    fn adc_voltage_validation_and_half_up_conversion() {
        let mut board = Pico2::new();
        board.set_adc_voltage(0, 1.2345).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1235));
        board.soc_mut().periph.adc_mut().write(Tick(0), 0, 1 | 4);
        board.soc_mut().periph.adc_mut().step(Tick(300));
        assert_eq!(
            board.soc_mut().periph.adc().debug_read(4),
            1235 * 4095 / 3300
        );
    }

    #[test]
    fn bootsel_during_a_reset_shows_the_usb_drive() {
        let mut board = Pico2::new();
        assert_eq!(board.input_capabilities().buttons, ["bootsel", "run", "3v3_en"]);
        assert!(board.copy_to_boot_drive(&[]).is_err());
        board.set_button("bootsel", true).unwrap();
        board.reset().unwrap();
        board.set_button("bootsel", false).unwrap();
        assert_eq!(board.boot_drive(), Some("RP2350"));
    }
}

#[cfg(test)]
mod semihosting_tests {
    use super::*;
    use mimop::{
        board::Board,
        semihosting::{Semihost, SemihostStop, run_semihosting_until},
    };
    #[test]
    fn board_driver_steps_then_intercepts() {
        let mut board = Pico2::new();
        let pc = 0x2000_0100;
        mimop::rtt_poller::RttMemory::write_memory(
            board.soc_mut(),
            pc,
            &[0x00, 0xbf, 0xab, 0xbe],
        );
        let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut board.soc_mut().core0 else {
            panic!("ARM expected")
        };
        cpu.reg.set_pc(pc);
        cpu.reg.r[0] = 0x10;
        let mut host = Semihost::new("", 125_000_000, 0);
        assert_eq!(
            run_semihosting_until(&mut board, &mut host, Tick(5)),
            SemihostStop::Call(0)
        );
        assert_eq!(board.current_tick(), Tick(1));
    }
}

#[cfg(test)]
mod incremental_mmio_warning_tests {
    use super::*;
    use mimop::board::{Board, MmioPolicy};
    use mimop_rp2350::system::CpuCore;

    #[test]
    fn board_warning_count_and_slice_match_full_list() {
        let mut board = Pico2::new();
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        board
            .system
            .bus
            .sram_mut()
            .load(0x2000_0000, &0x6008u16.to_le_bytes());
        if let CpuCore::Arm(cpu) = &mut board.system.core0 {
            cpu.set_pc(0x2000_0000);
            cpu.reg.r[1] = 0x4016_0100;
        }
        board.step_one();
        let all = board.lenient_mmio_warnings();
        assert_eq!(all.len(), 1);
        assert_eq!(board.lenient_mmio_warning_count(), all.len());
        assert_eq!(board.lenient_mmio_warnings_from(0), all);
        assert!(board.lenient_mmio_warnings_from(2).is_empty());
    }
}

// RP2350 §12.7.3.9. A board snapshot must own both ends of a paired bus.
#[test]
fn missing_usb_companion() {
    use mimop::state::SaveState;
    let mut host = Pico2::new();
    let _peer = mimop_rp_common::usb::Companion::new(&mut host.system, rp2350::system::Rp2350System::new()).unwrap();
    let bytes = host.save_state().unwrap();
    assert!(Pico2::new().restore_state(&bytes).is_err());
}
