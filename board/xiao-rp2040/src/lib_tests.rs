#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = XiaoRp2040::new();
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
        let board = XiaoRp2040::new();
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
    fn drive_survives_firmware_reload() {
        let mut board = XiaoRp2040::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = Board::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = XiaoRp2040::new();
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
    fn header_aliases_follow_pin_map() {
        let board = XiaoRp2040::new();
        assert_eq!(board.pin_by_name("D3"), Some(29));
        assert_eq!(board.pin_by_name("A0"), Some(26));
        assert_eq!(board.pin_by_name("D10"), Some(3));
        assert_eq!(board.pin_by_name("D11"), None);
    }

    #[test]
    fn bootsel_is_advertised_and_settable() {
        let mut board = XiaoRp2040::new();
        assert_eq!(board.input_capabilities().buttons, vec!["bootsel", "run"]);
        board.set_button("bootsel", true).unwrap();
        assert!(board.bootsel_pressed());
    }

    #[test]
    fn raw_gpio_word_replaces_host_drive() {
        let mut board = XiaoRp2040::new();
        board.drive_gpio(2, Some(false)).unwrap();
        board.set_gpio_input(4);
        assert_eq!(board.external_gpio_drive().drive, (1u64 << 30) - 1);
        assert_eq!(board.external_gpio_drive().level, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }
    #[test]
    fn bootsel_during_a_reset_shows_the_usb_drive() {
        let mut board = XiaoRp2040::new();
        board.set_button("bootsel", true).unwrap();
        board.reset().unwrap();
        board.set_button("bootsel", false).unwrap();
        assert_eq!(board.boot_drive(), Some("RPI-RP2"));
    }

    #[test]
    fn run_pin_reset_restarts_execution_and_preserves_host_drive() {
        use mimop::components::gpio::component::ComponentType;
        use mimop::components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
        let mut board = XiaoRp2040::new();
        board
            .soc_mut()
            .set_boot_params(0x2000_0000, 0x2000_4000, 0x2000_0000);
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        board.soc_mut().core0.cpu.pc = 0x2000_0000;
        board.drive_gpio(2, Some(true)).unwrap();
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
        board.step_one();
        let tick = board.soc().current_tick;
        board.soc_mut().core0.cpu.pc = 0x2000_0010;
        board.reset().unwrap();
        assert_eq!(board.soc().current_tick, tick);
        assert_eq!(board.soc().core0.cpu.pc, 0x2000_0000);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 10), 0);
        assert_eq!(board.input_capabilities().buttons, vec!["bootsel", "run", "key"]);
        board.step_one();
        assert!(board.soc().current_tick > tick);
    }
    #[test]
    fn host_adc_shadow_survives_warm_reset_and_rejects_invalid_input() {
        let mut board = XiaoRp2040::new();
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
        let mut board = super::XiaoRp2040::new();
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
        let mut board = XiaoRp2040::new();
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
