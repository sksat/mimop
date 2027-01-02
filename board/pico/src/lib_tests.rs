#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = Pico::new();
        assert_eq!(board.input_capabilities().gpio_drive_mask, (1u64 << 30) - 1);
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
        assert!(board.input_capabilities().reset);
        board.reset().unwrap();
    }

    #[test]
    fn aliases_and_uart_capabilities_match_board() {
        let board = Pico::new();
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
        let mut board = Pico::new();
        let pc = 0x2000_0000;
        let code = [0x4801u16, 0x6801, 0x6801];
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
        board.soc_mut().core0.cpu.pc = pc;
        board.drive_gpio(2, Some(true)).unwrap();
        Board::step_one(&mut board);
        Board::step_one(&mut board);
        Board::step_one(&mut board);
        assert_ne!(board.soc().core0.cpu.r[1] & 4, 0);
    }

    #[test]
    fn circuit_button_names_preserve_component_order_and_first_duplicate_wins() {
        use mimop::components::gpio::component::ComponentType;
        use mimop::components::gpio::graph::{ComponentInstance, GpioWiring};
        let mut board = Pico::new();
        let graph = GpioWiring {
            components: vec![
                ComponentInstance {
                    component_type: ComponentType::PushButton,
                    label: "key".into(),
                },
                ComponentInstance {
                    component_type: ComponentType::PushButton,
                    label: "key".into(),
                },
            ],
            connections: Vec::new(),
        };
        board.load_components(&graph).unwrap();
        assert_eq!(
            board.input_capabilities().buttons,
            vec!["bootsel", "run", "3v3_en", "key", "key"]
        );
        board.set_button("key", true).unwrap();
        assert!(matches!(
            board.components().unwrap().component_state(0),
            Some(mimop::components::gpio::runtime::ComponentState::PushButton { pressed: true })
        ));
        assert!(matches!(
            board.components().unwrap().component_state(1),
            Some(mimop::components::gpio::runtime::ComponentState::PushButton { pressed: false })
        ));
    }

    #[test]
    fn raw_gpio_word_replaces_host_drive_and_cannot_pull_other_layer_low() {
        let mut board = Pico::new();
        board.set_gpio_input(4);
        assert_eq!(board.external_gpio_drive().drive, (1u64 << 30) - 1);
        assert_eq!(board.external_gpio_drive().level, 4);
        board.set_usb_attached(true);
        board.drive_gpio(24, Some(false)).unwrap();
        assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 24), 0);
        board.drive_gpio(2, None).unwrap();
        assert_eq!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn run_pin_reset_restarts_execution_and_preserves_board_inputs() {
        use mimop::components::gpio::component::ComponentType;
        use mimop::components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
        let mut board = Pico::new();
        board
            .soc_mut()
            .set_boot_params(0x2000_0000, 0x2000_4000, 0x2000_0000);
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        board.soc_mut().core0.cpu.pc = 0x2000_0000;
        board
            .load_components(&GpioWiring {
                components: vec![ComponentInstance {
                    component_type: ComponentType::PushButton,
                    label: "key".into(),
                }],
                connections: vec![Connection {
                    gpio: 10,
                    component_index: 0,
                    port: "out".into(),
                }],
            })
            .unwrap();
        board.set_button("key", true).unwrap();
        board.set_usb_attached(true);
        board.drive_gpio(2, Some(true)).unwrap();
        board.step_one();
        let tick = board.soc().current_tick;
        board.soc_mut().core0.cpu.pc = 0x2000_0010;
        board.reset().unwrap();
        assert_eq!(board.soc().current_tick, tick);
        assert_eq!(board.soc().core0.cpu.pc, 0x2000_0000);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 10), 0);
        assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 24), 0);
        assert!(board.usb_attached());
        assert_eq!(board.input_capabilities().buttons, vec!["bootsel", "run", "3v3_en", "key"]);
        assert!(matches!(
            board.components().unwrap().component_state(0),
            Some(mimop::components::gpio::runtime::ComponentState::PushButton { pressed: true })
        ));
        board.step_one();
        assert!(board.soc().current_tick > tick);
    }

    #[test]
    fn bootsel_during_a_reset_shows_the_usb_drive() {
        let mut board = Pico::new();
        assert!(board.copy_to_boot_drive(&[]).is_err());
        board.set_button("bootsel", true).unwrap();
        board.reset().unwrap();
        board.set_button("bootsel", false).unwrap();
        assert_eq!(board.boot_drive(), Some("RPI-RP2"));
    }

    #[test]
    fn run_pin_reset_updates_circuit_outputs_at_the_boundary() {
        use mimop::components::gpio::component::ComponentType;
        use mimop::components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
        use mimop::components::gpio::runtime::ComponentState;
        let mut board = Pico::new();
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        board.soc_mut().core0.cpu.pc = 0x2000_0000;
        board
            .soc_mut()
            .set_boot_params(0x2000_0000, 0x2000_4000, 0x2000_0000);
        board
            .load_components(&GpioWiring {
                components: vec![ComponentInstance {
                    component_type: ComponentType::Led,
                    label: "led".into(),
                }],
                connections: vec![Connection {
                    gpio: 3,
                    component_index: 0,
                    port: "anode".into(),
                }],
            })
            .unwrap();
        // GPIO3 to SIO, then drive it high.
        board.soc_mut().write_io_bank0(0x4001_4000 + 3 * 8 + 4, 5);
        board.soc_mut().write_sio(0x24, 1 << 3);
        board.soc_mut().write_sio(0x14, 1 << 3);
        board.step_one();
        assert_eq!(
            board.components().unwrap().component_state(0),
            Some(&ComponentState::Led { on: true })
        );
        board.reset().unwrap();
        assert_eq!(
            board.components().unwrap().component_state(0),
            Some(&ComponentState::Led { on: false })
        );
    }

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = Pico::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = Board::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = Pico::new();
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
    fn host_adc_shadow_survives_warm_reset_and_rejects_invalid_input() {
        let mut board = Pico::new();
        assert_eq!(board.host_adc_millivolts(0), None);
        board.set_adc_voltage(0, 1.650).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        assert!(board.set_adc_voltage(4, 2.0).is_err());
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        assert!(board.set_adc_voltage(0, f64::NAN).is_err());
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        board.reset().unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
    }

    #[test]
    fn adc_voltage_validation_and_half_up_conversion() {
        let mut board = super::Pico::new();
        board.set_adc_voltage(0, 1.2345).unwrap();
        board.soc_mut().periph.adc.write(Tick(0), 0, 1 | 4);
        board.soc_mut().periph.adc.step(Tick(250));
        assert_eq!(board.soc_mut().periph.adc.read(4), 1235 * 4095 / 3300);
        assert!(matches!(
            board.set_adc_voltage(4, 1.0),
            Err(InputError::InvalidArgument(_))
        ));
        assert!(matches!(
            board.set_adc_voltage(0, f64::NAN),
            Err(InputError::InvalidArgument(_))
        ));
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
        let mut board = Pico::new();
        let pc = 0x2000_0100;
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc, &[0x00, 0xbf, 0xab, 0xbe]);
        board.soc_mut().core0.cpu.pc = pc;
        board.soc_mut().core0.cpu.r[0] = 0x10;
        let mut host = Semihost::new("", 125_000_000, 0);
        assert_eq!(
            run_semihosting_until(&mut board, &mut host, Tick(5)),
            SemihostStop::Call(0)
        );
        assert_eq!(board.current_tick(), Tick(1));
    }
}

#[cfg(test)]
mod variant_reset_tests {
    use super::*;
    use mimop::board_io::BoardInput;
    use mimop_rp_common::errata::{ErrataConfig, Override};

    #[test]
    fn run_pin_reset_preserves_variant_and_override() {
        let variant =
            mimop_rp2040::errata::REGISTRY.variant("B0", "QFN56").unwrap();
        let mut board = Pico::with_errata(
            ErrataConfig::new(variant).with_override("RP2040-E1", Override::ForceOff),
        )
        .unwrap();
        board.reset().unwrap();
        assert_eq!(
            board
                .soc()
                .read_memory_u64(0x4000_0000, mimop::assert_dsl::MemWidth::U32,),
            Some(0x1000_2927)
        );
        assert_eq!(board.soc().bus.rom().read8(0x13), Some(1));
        assert!(!board.soc().errata().has(mimop_rp2040::errata::RP2040_E1));
        assert_eq!(board.soc().errata_config().variant, variant);
    }
}

#[cfg(test)]
mod incremental_mmio_warning_tests {
    use super::*;
    use mimop::board::{Board, MmioPolicy};

    #[test]
    fn board_warning_count_and_slice_match_full_list() {
        let mut board = Pico::new();
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(0x2000_0000, &0x6008u16.to_le_bytes());
        board.soc_mut().core0.cpu.pc = 0x2000_0000;
        board.soc_mut().core0.cpu.r[1] = 0x4006_c100;
        board.step_one();
        let all = board.lenient_mmio_warnings();
        assert_eq!(all.len(), 1);
        assert_eq!(board.lenient_mmio_warning_count(), all.len());
        assert_eq!(board.lenient_mmio_warnings_from(0), all);
        assert!(board.lenient_mmio_warnings_from(2).is_empty());
    }
}
