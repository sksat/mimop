use mimop_core::board::{BoardControl, BoardSystem, LedStates};
use mimop_core::board_io::{BoardInput, BoardSignals};
use mimop_core::bus::BusAccessor;
use mimop_nucleo_h743zi2::NucleoH743zi2System;

#[test]
fn observed_step_matches_plain_step_and_reports_retirement() {
    use mimop_core::exec_observe::{ExecEvent, RecordingObserver};
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    let mut plain = NucleoH743zi2System::new();
    let mut observed = NucleoH743zi2System::new();
    for board in [&mut plain, &mut observed] {
        board.soc_mut().bus_mut().load_flash(0, &image);
        board.soc_mut().reset().unwrap();
    }
    let mut obs = RecordingObserver::default();
    for _ in 0..3 {
        assert_eq!(
            plain.step_one(),
            observed.step_one_observed(&mut obs).unwrap()
        );
    }
    assert_eq!(plain.snapshot(), observed.snapshot());
    assert!(obs.events.iter().any(|event| matches!(
        event,
        ExecEvent::Retired {
            pc: 0x0800_0040,
            ..
        }
    )));
}

#[test]
fn fixed_wiring() {
    let mut b = NucleoH743zi2System::new();
    assert_eq!(b.board_name(), "nucleo-h743zi2");
    for (name, pin) in [
        ("LD1", 16),
        ("LD3", 30),
        ("VCP_TX", 56),
        ("VCP_RX", 57),
        ("B1", 45),
    ] {
        assert_eq!(b.pin_by_name(name), Some(pin));
    }
    assert_eq!(b.pin_by_name("gpio64"), None);
    let bus = b.soc_mut().bus_mut();
    bus.write32(&(), 0x580244e0, 0x1e).unwrap();
    bus.write32(&(), 0x58020800, 0).unwrap();
    bus.write32(&(), 0x58020400, 0x10000001).unwrap();
    bus.write32(&(), 0x58021000, 4).unwrap();
    assert_eq!(b.leds(), [false; 3]);
    for (addr, val, expected) in [
        (0x58020414, 1, [true, false, false]),
        (0x58021014, 2, [true, true, false]),
        (0x58020414, 1 << 14, [false, true, true]),
    ] {
        b.soc_mut().cpu_write32(addr, val).unwrap();
        assert_eq!(b.leds(), expected);
        assert_eq!(b.led_states(), LedStates::Independent(expected));
    }
    for level in [false, true, false] {
        b.set_button("B1", level).unwrap();
        assert_eq!(b.gpio_pad_levels().unwrap() & (1 << 45) != 0, level);
    }
}

#[test]
fn vcp_requires_af7_at_frame_completion() {
    use mimop_core::board::UartRxAccept;
    use mimop_core::time::Tick;
    let mut b = NucleoH743zi2System::new();
    let s = b.soc_mut();
    s.bus_mut()
        .load_flash(0, &[0, 0, 1, 32, 9, 0, 0, 8, 0xfe, 0xe7]);
    s.reset().unwrap();
    for (a, v) in [
        (0x580244e0, 8),
        (0x580244e8, 1 << 18),
        (0x58020c00, 0xa0000),
        (0x4000480c, 100),
        (0x40004800, 13),
        (0x40004828, 65),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    b.run_until(Tick(2100));
    assert_eq!(b.push_uart_rx_paced(0, 1), UartRxAccept::ReceiverDisabled);
    b.soc_mut().cpu_write32(0x58020c24, 0x77).unwrap();
    b.soc_mut().cpu_write32(0x40004828, 66).unwrap();
    b.run_until(Tick(3200));
    b.soc_mut().cpu_write32(0x58020c24, 0).unwrap();
    assert_eq!(b.drain_uart_tx(0), b"B");
}

#[test]
fn fault_capabilities_cover_the_same_ram_windows_as_injection() {
    use mimop_core::fault::Fault;
    let mut b = NucleoH743zi2System::new();
    let caps = b.fault_capabilities();
    for addr in [
        0, 0x20000000, 0x24000000, 0x30000000, 0x30020000, 0x30040000, 0x38000000, 0x38800000,
    ] {
        let fault = Fault::SramXor { addr, xor: 1 };
        assert!(caps.supports(&fault), "{addr:#x}");
        b.inject_fault(&fault).unwrap();
        assert_eq!(b.soc().peek(addr as u32, 1), Some(1));
    }
}

#[test]
fn fitted_lse_crystal() {
    let mut b = NucleoH743zi2System::new();
    let s = b.soc_mut();
    s.cpu_write32(0x5802_4800, 1 << 8).unwrap();
    s.cpu_write32(0x5802_4470, 1).unwrap();
    assert_eq!(s.cpu_read32(0x5802_4470), Ok(3));
}

#[test]
fn rtt_prefers_dtcm_then_scans_sram_and_updates_the_ring() {
    use mimop_core::rtt_poller::{RttPoller, RttPollerConfig};
    for (addr, dtcm) in [
        (0x2407_ff00, false),
        (0x2407_ff00, true),
        (0x30000000, false),
        (0x38000000, false),
    ] {
        let mut b = NucleoH743zi2System::new();
        let cap = b.rtt_capability().unwrap();
        let mut poller = RttPoller::with_config(RttPollerConfig {
            symbol_addr: None,
            sram_base: cap.scan_range.sram_base,
            sram_size: cap.scan_range.sram_size,
        });
        for (cb, data) in [(addr, b'A'), (0x2000_0000, b'D')] {
            if data == b'D' && !dtcm {
                continue;
            }
            let ring: u32 = cb + 64;
            let mut header = mimop_core::rtt::RTT_ID.to_vec();
            for word in [1, 0, 0, ring, 8, 1, 0, 0] {
                header.extend(word.to_le_bytes());
            }
            assert_eq!(cap.memory.write_memory(cb, &header), 48);
            assert_eq!(cap.memory.write_memory(ring, &[data]), 1);
        }
        assert_eq!(cap.memory.write_memory(0x2002_0000, b"x"), 0);
        assert_eq!(cap.memory.write_memory(0x2407_ffff, b"xx"), 1);
        assert_eq!(
            poller.poll(cap.memory),
            Some((vec![if dtcm { b'D' } else { b'A' }], false))
        );
        assert_eq!(poller.poll(cap.memory), None);
    }
}

#[test]
fn attached_devices_round_trip() {
    use mimop_core::state::SaveState;
    use mimop_stm32h743::{
        gpio::PortId,
        i2c::{I2cDeviceModel, I2cId},
        spi::{SpiDeviceModel, SpiId},
    };
    let mut b = NucleoH743zi2System::new();
    b.attach_spi_device(SpiId::Spi6, SpiDeviceModel::Loopback, Some((PortId::B, 3)));
    b.attach_i2c_device(I2cId::I2c4, I2cDeviceModel::eeprom24(80, 256, 8, 1));
    let mut copy = NucleoH743zi2System::new();
    copy.restore_state(&b.save_state().unwrap()).unwrap();
    assert_eq!(copy.spi_port(SpiId::Spi6).devices()[0].cs, Some(19));
    assert_eq!(copy.i2c_port(I2cId::I2c4).devices().len(), 1);
}

#[test]
fn uart0_double_buffer_idle_and_dma_reply() {
    use mimop_core::time::Tick;
    use mimop_nucleo_h743zi2::NucleoH753ziSystem;
    let mut b = NucleoH753ziSystem::new();
    let s = b.soc_mut();
    s.bus_mut()
        .load_flash(0, &[0, 0, 1, 32, 9, 0, 0, 8, 0xfe, 0xe7]);
    s.reset().unwrap();
    const RX: u32 = 0x4002_0010;
    const TX: u32 = RX + 24;
    const U: u32 = 0x4000_4800;
    const BUF: u32 = 0x3000_0000;
    // RM0433 Table 124. USART3 RX/TX on DMA1 streams 0/1, PD9/PD8 AF7.
    for (a, v) in [
        (0x580244e0, 8),
        (0x580244e8, 1 << 18),
        (0x580244d8, 1),
        (0x58020c00, 0xa0000),
        (0x58020c24, 0x77),
        (U + 12, 100),
        (U + 8, 192),
        (U, 29),
        (0x40020800, 45),
        (0x40020804, 46),
        (RX + 4, 4),
        (RX + 8, U + 36),
        (RX + 12, BUF),
        (RX + 16, BUF + 4),
        (RX, (1 << 18) | 0x501),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for byte in *b"abcdef" {
        assert!(b.push_uart_rx_paced(0, byte).is_accepted());
    }
    b.run_until(Tick(6500));
    let s = b.soc_mut();
    assert_eq!(s.peek(BUF, 4), Some(u32::from_le_bytes(*b"abcd")));
    assert_eq!(s.peek(BUF + 4, 2), Some(0x6665));
    assert_ne!(s.cpu_read32(RX).unwrap() & (1 << 19), 0);
    assert_eq!(s.cpu_read32(RX + 4), Ok(2));
    assert_eq!(s.cpu_read32(U + 28).unwrap() & 16, 0);
    b.run_until(Tick(7100));
    let s = b.soc_mut();
    assert_ne!(s.cpu_read32(U + 28).unwrap() & 16, 0);
    s.cpu_write32(U + 32, 16).unwrap();
    assert_eq!(s.cpu_read32(U + 28).unwrap() & 16, 0);
    for (a, v) in [(TX + 4, 6), (TX + 8, U + 40), (TX + 12, BUF), (TX, 0x441)] {
        s.cpu_write32(a, v).unwrap();
    }
    b.run_until(Tick(14000));
    assert_eq!(b.drain_uart_tx(0), b"abcdef");
}
