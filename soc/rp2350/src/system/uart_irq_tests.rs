use super::{CpuCore, Rp2350System};

fn parked_system() -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xE7FEu16.to_le_bytes());
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        unreachable!()
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2008_0000);
    sys
}

fn rx_system(port: usize, mask: u32) -> Rp2350System {
    let mut sys = parked_system();
    let uart = if port == 0 {
        &mut sys.periph.uart0
    } else {
        &mut sys.periph.uart1
    };
    uart.write(0x030, 0x201);
    uart.write(0x038, mask);
    sys.set_uart_rx_baud_override(port as u8, Some(115_200));
    sys
}

#[test]
fn paced_rx_routes_after_frame_and_uses_each_port_irq() {
    for (port, irq) in [(0, 33), (1, 34)] {
        let mut sys = rx_system(port, 1 << 4);
        assert!(sys.push_uart_rx_paced(port as u8, b'A').is_accepted());
        let due = if port == 0 {
            sys.periph.uart0.next_wire_due()
        } else {
            sys.periph.uart1.next_wire_due()
        };
        while sys.current_tick().0 < due - 1 {
            sys.step_one();
        }
        assert_eq!(sys.nvic0.pending_word(1) & (1 << (irq - 32)), 0);
        sys.step_one();
        assert_ne!(sys.nvic0.pending_word(1) & (1 << (irq - 32)), 0);
        assert_ne!(sys.irq_lines[0] & (1u64 << irq), 0);
        assert_ne!(sys.irq_lines[1] & (1u64 << irq), 0);
        assert_eq!(sys.nvic1.pending_word(1) & (1 << (irq - 32)), 0);
    }
}

#[test]
fn masked_rx_and_icr_clear_drop_line() {
    let mut sys = rx_system(0, 0);
    assert!(sys.push_uart_rx_paced(0, b'A').is_accepted());
    let due = sys.periph.uart0.next_wire_due();
    while sys.current_tick().0 <= due {
        sys.step_one();
    }
    assert_eq!(sys.irq_lines[0] & (1u64 << 33), 0);
    assert_eq!(sys.nvic0.pending_word(1) & 2, 0);
    sys.periph.uart0.write(0x038, 1 << 4);
    sys.step_one();
    assert_ne!(sys.irq_lines[0] & (1u64 << 33), 0);
    sys.periph.uart0.write(0x044, 1 << 4);
    sys.step_one();
    assert_eq!(sys.irq_lines[0] & (1u64 << 33), 0);
}

#[test]
fn overrun_error_routes_and_icr_clears_each_uart_line() {
    for (port, irq) in [(0, 33), (1, 34)] {
        let mut sys = rx_system(port, 1 << 10);
        let uart = if port == 0 {
            &mut sys.periph.uart0
        } else {
            &mut sys.periph.uart1
        };
        for byte in 0..40 {
            uart.inject_rx(byte);
        }
        assert_ne!(uart.read(0x040) & (1 << 10), 0);
        sys.step_one();
        assert_ne!(sys.irq_lines[0] & (1u64 << irq), 0);
        assert_ne!(sys.nvic0.pending_word(1) & (1 << (irq - 32)), 0);
        let uart = if port == 0 {
            &mut sys.periph.uart0
        } else {
            &mut sys.periph.uart1
        };
        uart.write(0x044, 1 << 10);
        sys.step_one();
        assert_eq!(sys.irq_lines[0] & (1u64 << irq), 0);
    }
}

#[test]
fn uart_line_reaches_running_core1() {
    let mut sys = rx_system(0, 1 << 4);
    let CpuCore::Arm(cpu) = &mut sys.core1 else {
        unreachable!()
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.set_sp_main(0x2008_0000);
    sys.core1_running = true;
    assert!(sys.push_uart_rx_paced(0, b'A').is_accepted());
    let due = sys.periph.uart0.next_wire_due();
    while sys.current_tick().0 <= due {
        sys.step_one();
    }
    assert_ne!(sys.nvic1.pending_word(1) & 2, 0);
}

#[test]
fn uart_irq_line_feeds_eppb_nmi_mask() {
    let mut sys = parked_system();
    sys.scs0.eppb_write(4, 1 << 1);
    sys.periph.uart0.write(0x024, 1);
    sys.periph.uart0.write(0x030, 0x101);
    sys.periph.uart0.write(0x038, 1 << 5);
    sys.periph.uart0.write(0, b'X' as u32);
    sys.step_one();
    assert_ne!(sys.irq_lines[0] & (1u64 << 33), 0);
    assert!(sys.scs0.nmi_pending() || sys.scs0.nmi_active());
}

#[test]
fn tx_and_receive_timeout_route_uart0() {
    let mut tx = parked_system();
    tx.periph.uart0.write(0x024, 1);
    tx.periph.uart0.write(0x030, 0x101);
    tx.periph.uart0.write(0x038, 1 << 5);
    tx.periph.uart0.write(0, b'X' as u32);
    tx.step_one();
    assert_ne!(tx.nvic0.pending_word(1) & 2, 0);

    let mut rt = rx_system(0, 1 << 6);
    assert!(rt.push_uart_rx_paced(0, b'A').is_accepted());
    let rx_due = rt.periph.uart0.next_wire_due();
    while rt.current_tick().0 <= rx_due {
        rt.step_one();
    }
    assert_eq!(rt.nvic0.pending_word(1) & 2, 0);
    let rt_due = rt.periph.uart0.next_wire_due();
    assert!(rt_due > rx_due);
    while rt.current_tick().0 <= rt_due {
        rt.step_one();
    }
    assert_ne!(rt.nvic0.pending_word(1) & 2, 0);
}

#[test]
fn late_tx_mask_asserts_line_from_existing_ris() {
    let mut sys = parked_system();
    sys.periph.uart0.write(0x024, 1);
    sys.periph.uart0.write(0x030, 0x101);
    sys.periph.uart0.write(0, b'X' as u32);
    sys.step_one();
    assert_ne!(sys.periph.uart0.read(0x03c) & (1 << 5), 0);
    assert_eq!(sys.irq_lines[0] & (1u64 << 33), 0);
    sys.periph.uart0.write(0x038, 1 << 5);
    sys.step_one();
    assert_ne!(sys.irq_lines[0] & (1u64 << 33), 0);
    assert_ne!(sys.nvic0.pending_word(1) & 2, 0);
}

#[test]
fn direct_mask_write_reaches_nvic_before_first_batch_window() {
    for batched in [false, true] {
        let mut sys = parked_system();
        sys.periph.uart0.write(0x024, 1);
        sys.periph.uart0.write(0x030, 0x101);
        sys.periph.uart0.write(0, b'X' as u32);
        sys.step_one();
        assert_eq!(sys.irq_lines[0] & (1u64 << 33), 0);
        assert_ne!(sys.periph.uart0.read(0x03c) & (1 << 5), 0);
        sys.periph.uart0.write(0x038, 1 << 5);
        let end = mimop::time::Tick(sys.current_tick().0 + 1);
        if batched {
            sys.run_until(end);
        } else {
            sys.step_one();
        }
        assert_eq!(sys.current_tick(), end);
        assert_ne!(sys.irq_lines[0] & (1u64 << 33), 0);
        assert_ne!(sys.nvic0.pending_word(1) & 2, 0);
    }
}

// RP2350 §9.4 and PADS_BANK0.GPIO2. Releasing isolation can change CTS.
#[test]
fn cts_resamples_when_input_enable_changes() {
    let mut sys = Rp2350System::new();
    sys.periph.io_bank0.write(super::IO_BANK0_BASE + 20, 2);
    sys.set_gpio_drive(4, 4);
    assert_eq!(sys.periph.uart0.read(24) & 1, 1);
    sys.periph.configure_pad(12, 0x40);
    assert_eq!(sys.periph.uart0.read(24) & 1, 0);
    sys.periph.configure_pad(12, 0);
    assert_eq!(sys.periph.uart0.read(24) & 1, 1);
}
