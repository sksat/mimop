#[cfg(test)]
mod tests {
    use super::*;
    use mimop_core::board::{BoardDebug, BoardInput, BoardSignals};

    #[test]
    fn load_reset_preserves_variant_and_override() {
        use mimop_rp_common::errata::{
            ChipVariant, ErrataConfig, Override, Package, Rp2350Stepping, Stepping,
        };
        let variant =
            ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60).unwrap();
        let mut board = XiaoRp2350System::with_errata(
            ErrataConfig::new(variant).with_override("RP2350-E8", Override::ForceOff),
        )
        .unwrap();
        board.system.step_one();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        // Tick 0 proves the SoC was rebuilt rather than kept as constructed.
        assert_eq!(board.system.current_tick(), Tick(0));
        assert_eq!(board.system.periph.sysctrl.sysinfo.read(0), 0x2000_4927);
        assert_eq!(board.system.bus.rom().read8(0x13), Some(2));
        assert!(!board.system.errata().has(mimop_rp2350::errata::RP2350_E8));
        assert_eq!(board.system.errata_config().variant, variant);
    }

    #[test]
    fn default_state() {
        let sys = XiaoRp2350System::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
    }

    #[test]
    fn gpio_snapshot_48_pins() {
        let sys = XiaoRp2350System::new();
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
    }

    #[test]
    fn gpio_snapshot_reflects_resolved_lo_and_hi_banks() {
        // Regression: `gpio_output_state()` once hard-coded 0; it must mirror
        // the SoC's resolved GPIO state on both banks.
        let mut sys = XiaoRp2350System::new();
        sys.system.resolved_gpio.set_out(1 << 25);
        sys.system.resolved_gpio.set_oe(1 << 25);
        sys.system.resolved_gpio_hi.set_out(1 << 8); // hi bit 8 → GPIO40
        sys.system.resolved_gpio_hi.set_oe(1 << 8);
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
        assert_eq!(snap.output & (1u64 << 25), 1u64 << 25, "lo bank GPIO25");
        assert_eq!(snap.output & (1u64 << 40), 1u64 << 40, "hi bank GPIO40");
        assert_eq!(snap.output_enable & (1u64 << 25), 1u64 << 25);
        assert_eq!(snap.output_enable & (1u64 << 40), 1u64 << 40);
    }

    #[test]
    fn cpu_registers_exposes_real_arm_schema() {
        use mimop_core::board::{BoardDebug, RegValue};
        let mut sys = XiaoRp2350System::new();
        if let mimop_rp2350::system::CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.r[3] = 0xAABB_CCDD;
            state.reg.s[5] = 0x1234_5678;
            state.reg.fpscr = 0xFEED_FACE;
            state.reg.faultmask = true;
        }
        let regs = sys.cpu_registers();
        assert_eq!(regs.arch_name(), "ARMv8-M");
        assert_eq!(regs.get("r3"), Some(RegValue::U32(0xAABB_CCDD)));
        assert_eq!(regs.get("s5"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("fpscr"), Some(RegValue::U32(0xFEED_FACE)));
        assert_eq!(regs.get("faultmask"), Some(RegValue::U32(1)));
    }

    #[test]
    fn rtt_capability_is_wired_for_xiao_rp2350() {
        // Both RP2350 boards must surface RttMemory via the shared SoC impl;
        // round-trip a tag through SRAM to prove the path. The SRAM window
        // rides along in the same value, so the two halves cannot drift apart.
        use mimop_core::board::BoardSystem;
        use mimop_core::rtt_poller::RttScanRange;
        let mut sys = XiaoRp2350System::new();
        let cap = sys
            .rtt_capability()
            .expect("XIAO RP2350 must surface an RTT capability");
        assert_eq!(
            cap.scan_range,
            RttScanRange::rp2350(),
            "XIAO RP2350 must advertise the same 520 KB window as the Pico 2"
        );
        let addr = 0x2000_3000u32;
        assert_eq!(cap.memory.write_memory(addr, b"xiao"), 4);
        let mut buf = [0u8; 4];
        assert_eq!(cap.memory.read_memory(addr, &mut buf), 4);
        assert_eq!(&buf, b"xiao");
    }

    /// GPIO count of the RP2350A (QFN-60) — the package the XIAO RP2350
    /// carries, and the real upper bound on its header pins.
    ///
    /// Deliberately not 48. That is the RP2350B (QFN-80), and it is also what
    /// `Rp2350System` models, because the SoC crate backs both packages. So a
    /// header pin mistakenly claiming GPIO30-47 would still resolve to a live
    /// register and behave plausibly at runtime — `PIN_MAP` is the only place
    /// the package boundary is written down, which is what makes checking it
    /// here worth doing.
    const RP2350A_GPIO_COUNT: u8 = 30;

    /// GPIO numbers in `gpios` that a bank of `bank_size` pins cannot bond out.
    fn gpios_outside_bank(gpios: &[u8], bank_size: u8) -> Vec<u8> {
        gpios.iter().copied().filter(|&n| n >= bank_size).collect()
    }

    #[test]
    fn bank_check_rejects_gpios_only_the_rp2350b_bonds_out() {
        // WF-A boundary case. `pin_map_maps_all_digital_pins` used to bound
        // the header GPIOs by `< 48`, which is the RP2350B's bank, so every
        // GPIO the wider package exposes was accepted on a 30-pin part and a
        // D-pin typo'd into GPIO30-47 sailed through. Pin the edge itself:
        // 29 is the last real RP2350A GPIO, 30 is the first one that is not.
        assert!(gpios_outside_bank(&[0, 29], RP2350A_GPIO_COUNT).is_empty());
        assert_eq!(gpios_outside_bank(&[30], RP2350A_GPIO_COUNT), vec![30]);
        assert_eq!(
            gpios_outside_bank(&[29, 30, 47, 48], RP2350A_GPIO_COUNT),
            vec![30, 47, 48]
        );

        // And confirm the old bound was the hole, not a stricter check that
        // happened to be written oddly: under `< 48` those same pins pass.
        assert!(gpios_outside_bank(&[30, 47], 48).is_empty());
    }

    #[test]
    fn user_led_default_off() {
        // At reset GPIO25 is not output-enabled, so the active-low user LED
        // reads OFF (an un-driven pin must never look lit).
        let sys = XiaoRp2350System::new();
        assert_eq!(sys.led_states(), LedStates::Single { on: false });
    }

    #[test]
    fn led_states_reflects_gpio25_active_low() {
        let mut sys = XiaoRp2350System::new();
        // Output-enabled and driven LOW → LED ON (active-low).
        sys.system.resolved_gpio.set_oe(1 << 25);
        sys.system.resolved_gpio.set_out(0);
        assert_eq!(sys.led_states(), LedStates::Single { on: true });
        assert!(sys.led_user_on());

        // Driven HIGH → LED OFF.
        sys.system.resolved_gpio.set_out(1 << 25);
        assert_eq!(sys.led_states(), LedStates::Single { on: false });

        // Not output-enabled (input / Hi-Z) → OFF regardless of OUT.
        sys.system.resolved_gpio.set_oe(0);
        sys.system.resolved_gpio.set_out(0);
        assert_eq!(sys.led_states(), LedStates::Single { on: false });
    }

    #[test]
    fn neopixel_power_and_data_observation() {
        let mut sys = XiaoRp2350System::new();
        assert!(!sys.neopixel_power_on());
        assert!(!sys.neopixel_data_high());
        // GP23 = NeoPixel power (active-high), GP22 = WS2812 data line.
        sys.system.resolved_gpio.set_oe((1 << 23) | (1 << 22));
        sys.system.resolved_gpio.set_out((1 << 23) | (1 << 22));
        assert!(sys.neopixel_power_on());
        assert!(sys.neopixel_data_high());
    }

    #[test]
    fn pin_map_maps_all_digital_pins() {
        use mimop_core::board::{BoardMeta, PinFunction};

        // 14-pin XIAO header: D0-D10 + 3V3 + GND + 5V.
        assert_eq!(XiaoRp2350Meta::PIN_MAP.len(), 14);
        assert_eq!(XiaoRp2350Meta::NAME, "Seeeduino XIAO RP2350");

        // Physical pins are 1..=14, contiguous and in order.
        let physical: Vec<u8> = XiaoRp2350Meta::PIN_MAP
            .iter()
            .map(|p| p.physical_pin)
            .collect();
        assert_eq!(physical, (1..=14).collect::<Vec<u8>>());

        // D0..D10 GPIO numbers, per the Seeed XIAO RP2350 pinout.
        let gpios: Vec<u8> = XiaoRp2350Meta::PIN_MAP
            .iter()
            .filter_map(|p| match p.function {
                PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) => Some(n),
                _ => None,
            })
            .collect();
        assert_eq!(gpios, vec![26, 27, 28, 5, 6, 7, 0, 1, 2, 4, 3]);

        // Every GPIO number is inside the RP2350A bank and appears once.
        let mut sorted = gpios.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), gpios.len(), "duplicate GPIO in PIN_MAP");
        assert_eq!(
            gpios_outside_bank(&gpios, RP2350A_GPIO_COUNT),
            Vec::<u8>::new(),
            "header GPIO outside the RP2350A bank (0-{})",
            RP2350A_GPIO_COUNT - 1
        );

        // Only D0/D1/D2 are analog-capable (Seeed: "19 GPIOs, 3 analog").
        let adc: Vec<(u8, u8)> = XiaoRp2350Meta::PIN_MAP
            .iter()
            .filter_map(|p| match p.function {
                PinFunction::GpioAdc(gpio, ch) => Some((gpio, ch)),
                _ => None,
            })
            .collect();
        assert_eq!(adc, vec![(26, 0), (27, 1), (28, 2)]);

        // Power rails on the last three physical pins.
        assert!(matches!(
            XiaoRp2350Meta::PIN_MAP[11].function,
            PinFunction::Power3v3
        ));
        assert!(matches!(
            XiaoRp2350Meta::PIN_MAP[12].function,
            PinFunction::Gnd
        ));
        assert!(matches!(
            XiaoRp2350Meta::PIN_MAP[13].function,
            PinFunction::Vbus
        ));
    }

    #[test]
    fn pin_map_does_not_expose_onboard_led_pins() {
        // GP25 (user LED), GP22/GP23 (WS2812 data/power) are board-internal
        // and must not be published as header pins.
        use mimop_core::board::{BoardMeta, PinFunction};
        for pin in XiaoRp2350Meta::PIN_MAP {
            if let PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) = pin.function {
                assert!(
                    !matches!(n, 22 | 23 | 25),
                    "onboard-only GPIO{n} leaked into the header map"
                );
            }
        }
    }

    #[test]
    fn read_memory_reads_sram() {
        use mimop_core::assert_dsl::MemWidth;
        let mut sys = XiaoRp2350System::new();
        // Seed SRAM through the RTT memory accessor (same SoC memory).
        let addr = 0x2000_1000u32;
        sys.rtt_capability()
            .unwrap()
            .memory
            .write_memory(addr, &0xDEAD_BEEFu32.to_le_bytes());

        assert_eq!(
            sys.read_memory(u64::from(addr), MemWidth::U32),
            Some(0xDEAD_BEEF)
        );
        assert_eq!(sys.read_memory(u64::from(addr), MemWidth::U8), Some(0xEF));
        // Unmapped address stays `None` rather than reading as zero.
        assert_eq!(sys.read_memory(0x0100_0000, MemWidth::U32), None);
    }

    #[test]
    fn load_elf_preserves_arch_selection() {
        use mimop_rp2350::system::{Arch, CpuCore};
        let mut sys = XiaoRp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        // Invalid ELF: the load fails, but the reset path must keep ArchSel.
        let _ = sys.load_elf(&[]);
        assert!(matches!(sys.system.core0, CpuCore::RiscV(_)));
        assert!(matches!(sys.system.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn push_uart_rx_routes_to_the_selected_port() {
        let mut sys = XiaoRp2350System::new();
        sys.push_uart_rx(0, b'A');
        assert!(sys.system.periph.uart0.rx_available());
        assert!(!sys.system.periph.uart1.rx_available());

        sys.push_uart_rx(1, b'B');
        assert!(sys.system.periph.uart1.rx_available());

        // Out-of-range index is a no-op on both directions.
        sys.push_uart_rx(7, b'C');
        assert!(sys.drain_uart_tx(7).is_empty());
    }

    #[test]
    fn load_elf_rejects_garbage_with_an_error() {
        let mut sys = XiaoRp2350System::new();
        let err = sys
            .load_elf(b"not an elf")
            .expect_err("must reject garbage");
        assert!(!err.is_empty());
        // Must delegate to Rp2350System, not return the skeleton's stub error.
        assert!(
            !err.contains("not yet implemented"),
            "load_elf must delegate to Rp2350System, got: {err}"
        );
    }

    #[test]
    fn fault_policy_is_selectable_and_survives_load_elf() {
        use mimop_core::board::{BoardSystem, FaultPolicy};
        let mut sys = XiaoRp2350System::new();
        let board: &mut dyn BoardSystem = &mut sys;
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
        use mimop_core::board::{BoardSystem, MmioPolicy};
        let mut sys = XiaoRp2350System::new();
        let board: &mut dyn BoardSystem = &mut sys;
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Strict));
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert!(board.lenient_mmio_warnings().is_empty());

        let _ = board.load_elf(&[]);
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Lenient));
        assert_eq!(sys.system.mmio_policy(), MmioPolicy::Lenient);
    }

    #[test]
    fn lockup_report_through_the_trait() {
        use mimop_core::board::BoardSystem;
        use mimop_rp2350::system::CpuCore;
        let mut sys = XiaoRp2350System::new();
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
        let board: &mut dyn BoardSystem = &mut sys;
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
    use mimop_core::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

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
            let board = XiaoRp2350System::with_arch(arch);
            let registers = board.fault_capabilities().registers;
            assert_eq!(
                registers.iter().map(|(core, _)| *core).collect::<Vec<_>>(),
                expected_cores
            );
            for (_, names) in registers {
                assert_eq!(names, mimop_core::fault::arm_register_names());
            }
        }
    }

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = XiaoRp2350System::new();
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
        assert!(!board.input_capabilities().reset);
        assert!(matches!(board.reset(), Err(InputError::Unsupported(_))));
    }

    #[test]
    fn aliases_and_uart_capabilities_match_board() {
        let board = XiaoRp2350System::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "gpio2");
        assert_eq!(board.input_capabilities().paced_uart_ports, 3);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

#[cfg(test)]
mod board_io_detail_tests {
    use super::*;
    use mimop_core::board::BoardSystem;
    use mimop_core::board_io::{BoardInput, BoardSignals, InputError, UartParity};

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = XiaoRp2350System::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = XiaoRp2350System::new();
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
        assert_eq!(rx.bit_ticks_num, BoardSystem::sys_clk_hz(&board));
    }
    #[test]
    fn header_aliases_follow_pin_map() {
        let board = XiaoRp2350System::new();
        assert_eq!(board.pin_by_name("D3"), Some(5));
        assert_eq!(board.pin_by_name("A0"), Some(26));
        assert_eq!(board.pin_by_name("D10"), Some(3));
        assert_eq!(board.pin_by_name("D11"), None);
    }
    #[test]
    fn host_adc_shadow_survives_reload_and_rejects_invalid_input() {
        let mut board = XiaoRp2350System::new();
        assert_eq!(board.input_capabilities().adc_channels, 0b111);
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
            board.set_adc_voltage(3, 1.0),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        let _ = BoardSystem::load_elf(&mut board, &[]);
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
        let mut board = XiaoRp2350System::new();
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
    fn buttons_are_not_advertised() {
        let mut board = XiaoRp2350System::new();
        assert!(board.input_capabilities().buttons.is_empty());
        assert!(matches!(
            board.set_button("bootsel", true),
            Err(InputError::Unsupported(_))
        ));
    }
}

#[cfg(test)]
mod semihosting_tests {
    use super::*;
    use mimop_core::{
        board::BoardSystem,
        semihosting::{Semihost, SemihostStop, run_semihosting_until},
    };
    #[test]
    fn board_driver_steps_then_intercepts() {
        let mut board = XiaoRp2350System::new();
        let pc = 0x2000_0100;
        mimop_core::rtt_poller::RttMemory::write_memory(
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
