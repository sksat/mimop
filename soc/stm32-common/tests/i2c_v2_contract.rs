#[path = "i2c_support/trace.rs"]
mod trace;
use mimop::components::i2c_target::*;
use mimop::{state::RestoreState, time::Tick};
use mimop_stm32_common::ip::i2c_v2::{I2cV2, bit::*, reg::*};
use trace::Trace;
const TARGET: u32 = 0x50 << 1;
const ONE_BYTE: u32 = 1 << CR2_NBYTES_SHIFT;
struct Bus {
    controller: I2cV2,
    peer: Trace,
    ticks: u64,
}
impl Bus {
    fn new() -> Self {
        let mut peer = I2cPort::default();
        peer.attach(I2cComponent::register_file(80));
        let mut bus = Self {
            controller: I2cV2::default(),
            peer: Trace {
                port: peer,
                ..Default::default()
            },
            ticks: 0,
        };
        bus.write(
            CR1,
            CR1_PE
                | CR1_TXIE
                | CR1_RXIE
                | CR1_ADDRIE
                | CR1_NACKIE
                | CR1_STOPIE
                | CR1_TCIE
                | CR1_ERRIE
                | CR1_TXDMAEN
                | CR1_RXDMAEN,
        );
        bus
    }
    fn write(&mut self, offset: u32, value: u32) {
        self.controller.write(offset, value, !0, Tick(self.ticks))
    }
    fn read(&mut self, offset: u32) -> u32 {
        self.controller.read(offset, Tick(self.ticks))
    }
    fn advance(&mut self, count: u64) {
        self.ticks += count;
        self.controller.sync(Tick(self.ticks), &mut self.peer)
    }
    fn start(&mut self, mode: u32, count: u32) {
        assert_eq!(self.read(CR2) & CR2_START, 0);
        self.write(CR2, CR2_START | TARGET | mode | (count << CR2_NBYTES_SHIFT));
        // TIMINGR keeps its reset value 0, a valid two-kernel-cycle bit, not a stall.
        self.advance(2);
        assert_ne!(self.read(ISR) & ISR_BUSY, 0);
        self.advance(18);
        assert_eq!(self.read(CR2) & CR2_START, 0);
    }
    fn send(&mut self, value: u32) {
        assert_eq!(self.read(ISR) & (ISR_TXIS | ISR_TXE), ISR_TXIS | ISR_TXE);
        assert!(self.controller.ev_irq_line() && self.controller.tx_dma_request());
        self.write(TXDR, value);
        self.advance(18);
    }
    fn stopped(&mut self) {
        self.advance(2);
        assert_eq!(self.read(ISR) & (ISR_BUSY | ISR_STOPF), ISR_STOPF);
        assert!(self.controller.irq_line());
        self.write(ICR, ICR_STOPCF);
        assert!(!self.controller.irq_line());
    }
}

#[test]
fn l4_manual_stop_then_write_read() {
    write_read(0);
}

#[test]
fn g0_autoend_then_write_read() {
    write_read(CR2_AUTOEND);
}

fn write_read(auto: u32) {
    let mut bus = Bus::new();
    transfer(&mut bus, auto);
}

#[test]
fn host_address_and_scl_timeouts_do_not_interrupt_master() {
    let mut bus = Bus::new();
    let cr1 = bus.read(CR1);
    bus.write(CR1, 0);
    bus.write(TIMEOUTR, 0x8010_8123);
    bus.write(CR1, cr1 | CR1_SMBHEN);
    assert_eq!(bus.read(TIMEOUTR), 0x8010_8123);
    assert_eq!(bus.controller.unsupported(), None);
    transfer(&mut bus, CR2_AUTOEND);
    assert_eq!(bus.read(ISR) & ISR_TIMEOUT, 0);
}

fn transfer(bus: &mut Bus, auto: u32) {
    bus.start(auto, 3);
    for value in [5, 42, 43] {
        bus.send(value);
    }
    if auto == 0 {
        assert_ne!(bus.read(ISR) & ISR_TC, 0);
        bus.write(CR2, CR2_STOP);
    }
    bus.stopped();
    bus.write(ISR, ISR_TXE);
    bus.start(0, 1);
    bus.send(5);
    assert_ne!(bus.read(ISR) & ISR_TC, 0);
    assert!(bus.controller.ev_irq_line());
    bus.start(CR2_RD_WRN | CR2_AUTOEND, 2);
    for value in [42, 43] {
        bus.advance(18);
        assert_ne!(bus.read(ISR) & ISR_RXNE, 0);
        assert!(bus.controller.rx_dma_request() && bus.controller.irq_line());
        assert_eq!(bus.read(RXDR), value);
        assert!(!bus.controller.rx_dma_request());
    }
    bus.stopped();
}

#[test]
fn reload_and_restore() {
    let mut bus = Bus::new();
    bus.start(CR2_RELOAD, 1);
    bus.send(0);
    assert_ne!(bus.read(ISR) & ISR_TCR, 0);
    assert!(bus.controller.irq_line());
    bus.write(CR2, TARGET | CR2_AUTOEND | ONE_BYTE);
    bus.write(TXDR, 77);
    bus.advance(5);
    let state = serde_json::to_string(&(&bus.controller, &bus.peer.port)).unwrap();
    let (mut controller, mut peer): (I2cV2, I2cPort) = serde_json::from_str(&state).unwrap();
    controller.validate_restored().unwrap();
    controller.rebuild_caches();
    bus.advance(15);
    controller.sync(Tick(bus.ticks), &mut peer);
    assert_eq!(
        serde_json::to_string(&(controller, peer)).unwrap(),
        serde_json::to_string(&(&bus.controller, &bus.peer.port)).unwrap()
    );
    assert_eq!(bus.read(ISR), ISR_STOPF | ISR_TXE);
}

#[test]
fn nack_zero_length_and_unsupported() {
    let mut bus = Bus::new();
    bus.write(CR2, CR2_START | ONE_BYTE);
    bus.advance(22);
    assert_eq!(bus.read(ISR), ISR_STOPF | ISR_NACKF | ISR_TXE);
    assert!(bus.controller.ev_irq_line() && !bus.controller.er_irq_line());
    bus.write(ICR, ICR_STOPCF | ICR_NACKCF);
    assert!(!bus.controller.irq_line());
    bus.start(CR2_AUTOEND, 0);
    bus.stopped();
    for bit in [CR1_SBC, CR1_GCEN, CR1_SMBDEN, CR1_PECEN] {
        bus.controller.reset();
        bus.write(CR1, bit);
        assert!(bus.controller.unsupported().is_none());
    }
    for value in [CR2_START, CR2_ADD10] {
        bus.controller.reset();
        bus.write(CR2, value);
        assert_eq!(bus.controller.unsupported().is_some(), value == CR2_START);
    }
}

#[test]
fn timing_lanes_gate_and_disable() {
    let mut bus = Bus::new();
    bus.controller.set_apb_divider(3, Tick(0));
    bus.write(
        TIMINGR,
        (1 << TIMINGR_PRESC_SHIFT) | (1 << TIMINGR_SCLH_SHIFT) | 2,
    );
    bus.controller.write(TIMINGR, 0, 0xff, Tick(0));
    assert_eq!(
        bus.read(TIMINGR),
        (1 << TIMINGR_PRESC_SHIFT) | (1 << TIMINGR_SCLH_SHIFT)
    );
    bus.write(CR2, CR2_START | TARGET | ONE_BYTE);
    assert_eq!(bus.controller.next_event(), Some(Tick(18)));
    bus.controller.set_clock_enabled(false, Tick(0));
    bus.advance(18);
    assert_eq!(bus.controller.next_event(), None);
    bus.controller.set_kernel_ratio(5, 2);
    bus.controller.set_clock_enabled(true, Tick(18));
    assert_eq!(bus.controller.next_event(), Some(Tick(153)));
    bus.write(CR1, 0);
    bus.advance(135);
    assert_eq!(bus.read(ISR), ISR_TXE);
}

#[test]
fn data_nack_stops_even_in_softend() {
    let mut bus = Bus::new();
    bus.start(0, 2);
    bus.peer.reject_data = true;
    bus.write(TXDR, 1);
    bus.write(TXDR, 2);
    bus.advance(18);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_NACKF | ISR_TXE);
    bus.advance(2);
    assert_eq!(bus.read(ISR), ISR_STOPF | ISR_NACKF | ISR_TXE);
    bus.write(ICR, ICR_NACKCF);
    assert_eq!(bus.read(ISR), ISR_STOPF | ISR_TXE);
}

#[test]
fn unread_data_holds_bus_without_overrun() {
    let mut bus = Bus::new();
    bus.start(CR2_RD_WRN | CR2_AUTOEND, 2);
    bus.advance(18);
    assert_eq!(bus.controller.next_event(), Some(Tick(54)));
    bus.advance(16);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_RXNE | ISR_TXE);
    assert_eq!(bus.controller.next_event(), None);
    bus.controller =
        serde_json::from_value(serde_json::to_value(&bus.controller).unwrap()).unwrap();
    bus.controller.validate_restored().unwrap();
    bus.advance(10);
    bus.read(RXDR);
    assert!(bus.controller.rx_dma_request());
    assert_eq!(bus.controller.next_event(), Some(Tick(66)));
    bus.advance(1);
    assert_eq!(bus.peer.acks, [true]);
    bus.advance(1);
    bus.read(RXDR);
    assert!(!bus.controller.rx_dma_request());
    bus.stopped();
    assert_eq!(bus.peer.acks, [true, false]);
}

#[test]
fn invalid_restore() {
    let mut s = serde_json::to_value(I2cV2::new()).unwrap();
    s["ratio"] = serde_json::json!([1, 0]);
    assert!(
        serde_json::from_value::<I2cV2>(s)
            .unwrap()
            .validate_restored()
            .is_err()
    );
}

#[test]
fn l4_can_request_next_start_before_stop_finishes() {
    let mut bus = Bus::new();
    bus.start(CR2_RD_WRN | CR2_AUTOEND | 1, 1);
    bus.advance(18);
    bus.read(RXDR);
    bus.write(CR2, CR2_START | TARGET | ONE_BYTE);
    bus.advance(22);
    assert!(bus.controller.tx_dma_request());
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_STOPF | ISR_TXIS | ISR_TXE);
}

#[test]
fn early_stop_does_not_request_more_data() {
    let mut bus = Bus::new();
    bus.start(0, 2);
    bus.write(TXDR, 3);
    bus.write(CR2, CR2_STOP);
    bus.advance(18);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_TXE);
    assert!(!bus.controller.tx_dma_request());
    bus.stopped();
}

#[test]
fn txdr_preload_and_flush() {
    let mut bus = Bus::new();
    bus.write(TXDR, 2);
    assert_eq!(bus.read(ISR), 0);
    bus.write(ISR, ISR_TXE);
    assert_eq!(bus.read(ISR), ISR_TXE);
    bus.write(TXDR, 5);
    bus.start(CR2_AUTOEND, 1);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_TXE);
    bus.advance(18);
    bus.stopped();
}

#[test]
fn read_reload_keeps_ack_until_autoend() {
    let mut bus = Bus::new();
    bus.start(CR2_RD_WRN | CR2_RELOAD, 1);
    bus.advance(18);
    assert_ne!(bus.read(ISR) & ISR_TCR, 0);
    bus.read(RXDR);
    bus.write(CR2, CR2_RD_WRN | CR2_AUTOEND | TARGET | ONE_BYTE);
    bus.advance(18);
    bus.read(RXDR);
    bus.stopped();
    assert_eq!(bus.peer.acks, [true, false]);
}

#[test]
fn prescaled_kernel_rounds_each_phase_and_latches_clock_at_phase_start() {
    let mut bus = Bus::new();
    bus.write(
        TIMINGR,
        (2 << TIMINGR_PRESC_SHIFT) | (1 << TIMINGR_SCLH_SHIFT) | 2,
    );
    // 15 kernel cycles per bit at HCLK/kernel = 3/2.
    bus.controller.set_kernel_ratio(3, 2);
    bus.write(CR2, CR2_START | TARGET | ONE_BYTE | CR2_AUTOEND);
    for (end, flags) in [
        (23, ISR_BUSY),
        (226, ISR_BUSY | ISR_TXIS),
        (429, ISR_BUSY),
        (452, ISR_STOPF),
    ] {
        assert_eq!(bus.controller.next_event(), Some(Tick(end)));
        bus.advance(end - bus.ticks);
        assert_eq!(bus.read(ISR), flags | ISR_TXE);
        if flags & ISR_TXIS != 0 {
            bus.write(TXDR, 0);
        }
    }
    bus.controller.set_kernel_ratio(0, 0);
    bus.write(CR2, CR2_START | TARGET);
    bus.controller.set_apb_divider(4, Tick(452));
    assert_eq!(bus.controller.next_event(), Some(Tick(467)));
    bus.advance(15);
    bus.controller.set_kernel_ratio(1, 1);
    assert_eq!(bus.controller.next_event(), Some(Tick(1007)));
}

#[test]
fn tx_preload_during_send_and_stretch_on_empty() {
    let mut bus = Bus::new();
    bus.start(0, 3);
    bus.write(TXDR, 5);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_TXE | ISR_TXIS);
    assert!(bus.controller.tx_dma_request());
    bus.advance(17);
    bus.write(TXDR, 42);
    assert_eq!(bus.read(ISR), ISR_BUSY);
    assert!(!bus.controller.tx_dma_request());
    assert_eq!(bus.controller.next_event(), Some(Tick(38)));
    bus.advance(1);
    assert!(bus.controller.tx_dma_request());
    assert_eq!(bus.controller.next_event(), Some(Tick(56)));
    bus.advance(18);
    assert_eq!(bus.controller.next_event(), None);
    bus.advance(4);
    bus.write(TXDR, 43);
    assert!(!bus.controller.tx_dma_request());
    assert_eq!(bus.controller.next_event(), Some(Tick(78)));
    bus.advance(18);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_TXE | ISR_TC);
    let I2cComponent::RegisterFile { regs, .. } = &bus.peer.port.components()[0] else {
        unreachable!()
    };
    assert_eq!(&regs[5..7], &[42, 43]);
}

#[test]
fn drained_held_byte_is_not_reissued_at_ack() {
    let mut bus = Bus::new();
    let I2cComponent::RegisterFile { regs, .. } = bus.peer.port.component_mut(0).unwrap() else {
        unreachable!()
    };
    regs[..2].copy_from_slice(&[42, 43]);
    bus.start(CR2_RD_WRN, 2);
    bus.advance(34);
    assert_eq!(bus.read(RXDR), 42);
    assert_eq!(bus.read(RXDR), 43);
    bus.advance(2);
    assert_eq!(bus.read(ISR), ISR_BUSY | ISR_TXE | ISR_TC);
    assert_eq!(bus.peer.acks, [true, false]);
}

#[test]
fn kernel_ratio_tracks_gate_and_pclk_fallback() {
    let mut c = I2cV2::new();
    c.set_apb_divider(4, Tick(0));
    assert_eq!(c.kernel_ratio(), Some((4, 1)));
    for (h, k) in [(0, 2), (5, 0)] {
        c.set_kernel_ratio(5, 2);
        assert_eq!(c.kernel_ratio(), Some((5, 2)));
        c.set_clock_enabled(false, Tick(0));
        assert_eq!(c.kernel_ratio(), None);
        c.set_clock_enabled(true, Tick(0));
        assert_eq!(c.kernel_ratio(), Some((5, 2)));
        // Either zero restores the APB divider.
        c.set_kernel_ratio(h, k);
        assert_eq!(c.kernel_ratio(), Some((4, 1)));
    }
}

#[test]
fn h743_fractional_kernel_write() {
    let mut b = Bus::new();
    b.controller.set_kernel_ratio(5, 3);
    b.write(CR2, TARGET | ONE_BYTE | CR2_START | CR2_AUTOEND);
    // TIMINGR=0 gives 10/3 ticks per bit, rounded up per phase.
    b.advance(4 + 30);
    assert_ne!(b.controller.isr() & ISR_TXIS, 0);
    b.write(TXDR, 5);
    b.advance(30 + 3);
    assert_eq!(b.controller.isr() & (ISR_BUSY | ISR_STOPF), ISR_BUSY);
    b.advance(1);
    assert_eq!(b.controller.isr() & (ISR_BUSY | ISR_STOPF), ISR_STOPF);
    assert_eq!(b.controller.isr(), b.read(ISR));
}

// RM0444 §32.4, figures 290–295. TCR holds the ninth clock for the ACK decision.
#[test]
fn masked_match_and_software_nack() {
    let mut m = I2cV2::new();
    let mut s = I2cV2::new();
    s.write(OAR2, 0x82a0, !0, Tick(0));
    s.write(
        CR1,
        CR1_PE | CR1_SBC | CR1_RXDMAEN | CR1_ADDRIE,
        !0,
        Tick(0),
    );
    m.write(CR1, CR1_PE, !0, Tick(0));
    m.write(TXDR, 42, !0, Tick(0));
    m.write(CR2, CR2_START | 0xa6 | ONE_BYTE | CR2_AUTOEND, !0, Tick(0));
    m.sync(Tick(20), &mut s);
    assert!(s.ev_irq_line());
    assert_eq!(s.isr() >> 16, 0xa6);
    s.write(CR2, CR2_RELOAD | ONE_BYTE, !0, Tick(20));
    s.write(ICR, ICR_ADDRCF, !0, Tick(20));
    m.sync(Tick(40), &mut s);
    assert!(s.rx_dma_request());
    assert_ne!(s.isr() & ISR_TCR, 0);
    assert_eq!(s.read(RXDR, Tick(40)), 42);
    s.write(CR2, CR2_NACK | ONE_BYTE, !0, Tick(40));
    m.sync(Tick(64), &mut s);
    assert_ne!(m.isr() & ISR_NACKF, 0);
    assert_ne!(s.isr() & ISR_STOPF, 0);
}

// RM0351 §39.4, RM0433 §47.4. PEC includes the address and is counted in NBYTES.
#[test]
fn smbus_default_pec() {
    let mut m = I2cV2::new();
    let mut s = I2cV2::new();
    s.write(CR1, CR1_PE | CR1_SBC | CR1_SMBDEN | CR1_PECEN, !0, Tick(0));
    m.write(CR1, CR1_PE | CR1_PECEN, !0, Tick(0));
    m.write(TXDR, 42, !0, Tick(0));
    m.write(
        CR2,
        CR2_START | 0xc2 | (2 * ONE_BYTE) | CR2_AUTOEND | CR2_PECBYTE,
        !0,
        Tick(0),
    );
    m.sync(Tick(20), &mut s);
    s.write(CR2, CR2_PECBYTE | (2 * ONE_BYTE), !0, Tick(20));
    s.write(ICR, ICR_ADDRCF, !0, Tick(20));
    m.sync(Tick(38), &mut s);
    assert_eq!(s.read(RXDR, Tick(38)), 42);
    m.sync(Tick(58), &mut s);
    assert_eq!(s.read(RXDR, Tick(58)), 0x11);
    assert_eq!(s.isr() & (ISR_PECERR | ISR_STOPF), ISR_STOPF);
}

// RM0444 §32.4.12–13. Idle counts four clocks, extension counts 2048.
#[test]
fn smbus_timers_and_alert() {
    let mut s = I2cV2::new();
    let mut port = I2cPort::default();
    s.write(TIMEOUTR, 0x9001, !0, Tick(0));
    s.write(
        CR1,
        CR1_PE | CR1_ERRIE | CR1_ALERTEN | CR1_SMBHEN,
        !0,
        Tick(0),
    );
    assert_eq!(s.next_event(), Some(Tick(8)));
    s.write(TIMEOUTR, 0x1001, !0, Tick(0));
    assert_eq!(s.next_event(), None);
    s.write(TIMEOUTR, 0x9001, !0, Tick(0));
    s.sync(Tick(8), &mut port);
    assert_ne!(s.isr() & ISR_TIMEOUT, 0);
    s.write(ICR, ISR_TIMEOUT, !0, Tick(8));
    s.smba(true);
    assert_ne!(s.isr() & ISR_ALERT, 0);
    assert!(s.er_irq_line());
    s.reset();
    s.write(TIMEOUTR, 1 << 31, !0, Tick(0));
    s.write(CR1, CR1_PE | CR1_GCEN, !0, Tick(0));
    mimop_stm32_common::ip::i2c_line::submit(
        std::slice::from_mut(&mut s),
        mimop::board_io::I2cTransfer {
            bus: 1,
            address: 0,
            hz: 1,
            write: vec![5],
            read: 0,
            restart: false,
        },
        Tick(0),
        1,
    )
    .unwrap();
    s.sync(Tick(10), &mut port);
    assert_ne!(s.isr() & ISR_ADDR, 0);
    s.sync(Tick(2057), &mut port);
    assert_eq!(s.isr() & ISR_TIMEOUT, 0);
    s.sync(Tick(2058), &mut port);
    assert_ne!(s.isr() & ISR_TIMEOUT, 0);
}

// RM0433 §47.4. The read header follows a write header and both address bytes.
#[test]
fn ten_bit_read_with_restart() {
    let mut m = I2cV2::new();
    let mut s = I2cV2::new();
    s.write(OAR1, 0x86ab, !0, Tick(0));
    s.write(CR1, CR1_PE | CR1_TXDMAEN, !0, Tick(0));
    m.write(CR1, CR1_PE, !0, Tick(0));
    m.write(
        CR2,
        0x2ab | CR2_ADD10 | CR2_RD_WRN | CR2_START | ONE_BYTE | CR2_AUTOEND,
        !0,
        Tick(0),
    );
    m.sync(Tick(38), &mut s);
    assert_eq!(s.isr() >> 16, 0xf4);
    s.write(ICR, ICR_ADDRCF, !0, Tick(38));
    m.sync(Tick(58), &mut s);
    assert_eq!(s.isr() >> 16, 0xf5);
    s.write(ICR, ICR_ADDRCF, !0, Tick(58));
    assert!(s.tx_dma_request());
    s.write(TXDR, 0x65, !0, Tick(58));
    m.sync(Tick(78), &mut s);
    assert_eq!(m.read(RXDR, Tick(78)), 0x65);
    assert_eq!(s.isr() & (ISR_NACKF | ISR_STOPF), ISR_NACKF | ISR_STOPF);
}

// RM0351 §39.4, arbitration lost. The first zero wins even on the higher-numbered bus.
#[test]
fn arbitration_follows_sda() {
    use mimop_stm32_common::ip::i2c_line::{Wire, sync};
    let mut wire = Wire::new((1, [1, 2]), (2, [3, 4]), 2).unwrap();
    wire.refresh(|_, _, _| true);
    for loser in [0, 1] {
        let mut ips = [I2cV2::new(), I2cV2::new()];
        let mut port = [I2cPort::default(), I2cPort::default()];
        for (i, ip) in ips.iter_mut().enumerate() {
            ip.write(CR1, CR1_PE, !0, Tick(0));
            ip.write(
                CR2,
                CR2_START | if i == loser { 0x82 } else { 0x7e },
                !0,
                Tick(0),
            );
        }
        for at in [2, 20] {
            for i in 0..2 {
                sync(&mut ips, i, Tick(at), &mut port, Some(&wire));
            }
        }
        assert_ne!(ips[loser].isr() & ISR_ARLO, 0);
        assert_eq!(ips[1 - loser].isr() & ISR_ARLO, 0);
    }
}

// RM0444 §32.4.8. A nonzero OA2MSK excludes both reserved ranges.
#[test]
fn mask_excludes_reserved_and_bad_pec_is_nacked() {
    use mimop_stm32_common::ip::i2c::I2cBus;
    let mut s = I2cV2::new();
    s.write(OAR2, 0x8700, !0, Tick(0));
    s.write(CR1, CR1_PE | CR1_SBC | CR1_PECEN | CR1_ERRIE, !0, Tick(0));
    for a in [1, 7, 120, 127] {
        s.start();
        assert!(!s.address(a, false));
        s.stop()
    }
    s.start();
    assert!(s.address(0x61, false));
    s.write(CR2, CR2_PECBYTE | (2 * ONE_BYTE), !0, Tick(0));
    s.write(ICR, ICR_ADDRCF, !0, Tick(0));
    assert!(I2cBus::write(&mut s, 42));
    s.read(RXDR, Tick(0));
    assert!(!I2cBus::write(&mut s, 0));
    assert_ne!(s.isr() & ISR_PECERR, 0);
    assert!(s.er_irq_line());
}

// RM0351 §39.4.9. The controller retries an unacknowledged ten-bit header.
#[test]
fn ten_bit_retry_can_be_cancelled() {
    let mut m = I2cV2::new();
    let mut port = I2cPort::default();
    m.write(CR1, CR1_PE, !0, Tick(0));
    m.write(CR2, CR2_ADD10 | CR2_START | 0x155, !0, Tick(0));
    m.sync(Tick(40), &mut port);
    assert_ne!(m.isr() & ISR_BUSY, 0);
    m.write(ICR, ICR_ADDRCF, !0, Tick(40));
    m.sync(Tick(64), &mut port);
    assert_eq!(m.isr() & ISR_BUSY, 0);
}

// RM0444 §32.4 arbitration continues through data, after an identical address.
#[test]
fn simultaneous_masters_share_ack_until_first_differing_data_bit() {
    use mimop_stm32_common::ip::i2c_line::{Wire, sync};
    let mut wire = Wire::new((1, [1, 2]), (2, [3, 4]), 2).unwrap();
    wire.refresh(|_, _, _| true);
    let mut ips = [I2cV2::new(), I2cV2::new()];
    let mut ports = [I2cPort::default(), I2cPort::default()];
    ports[1].attach(I2cComponent::register_file(0x50));
    for (i, ip) in ips.iter_mut().enumerate() {
        ip.write(CR1, CR1_PE, !0, Tick(0));
        ip.write(TXDR, [0x71, 0x6f][i], !0, Tick(0));
        ip.write(CR2, CR2_START | 0xa0 | ONE_BYTE | CR2_AUTOEND, !0, Tick(0));
    }
    for at in [2, 20, 38, 40] {
        for i in 0..2 {
            sync(&mut ips, i, Tick(at), &mut ports, Some(&wire));
        }
    }
    assert_eq!(ips[0].isr() & (ISR_ARLO | ISR_BUSY), ISR_ARLO);
    assert_eq!(ips[1].isr() & (ISR_ARLO | ISR_NACKF | ISR_STOPF), ISR_STOPF);
}

// RM0351 §39.4, arbitration loss switches the controller to target mode.
#[test]
fn host_wins_address_and_can_address_the_loser() {
    use mimop_stm32_common::ip::i2c_line::{result, submit};
    let mut ip = I2cV2::new();
    let mut port = I2cPort::default();
    ip.write(OAR1, 0x8050, !0, Tick(0));
    ip.write(CR1, CR1_PE, !0, Tick(0));
    ip.write(CR2, CR2_START | 0x54, !0, Tick(0));
    let x = mimop::board_io::I2cTransfer {
        bus: 1,
        address: 40,
        write: vec![32],
        read: 0,
        restart: false,
        hz: 1,
    };
    submit(std::slice::from_mut(&mut ip), x.clone(), Tick(0), 2).unwrap();
    for at in [2, 20] {
        ip.sync(Tick(at), &mut port)
    }
    assert_eq!(ip.isr() & (ISR_ARLO | ISR_ADDR), ISR_ARLO | ISR_ADDR);
    ip.write(ICR, ISR_ARLO | ICR_ADDRCF, !0, Tick(20));
    ip.sync(Tick(40), &mut port);
    assert_eq!(ip.read(RXDR, Tick(40)), 32);
    submit(std::slice::from_mut(&mut ip), x, Tick(40), 2).unwrap();
    assert_eq!(
        result(std::slice::from_mut(&mut ip)).unwrap().acks,
        [true, true]
    );
}

// RM0444 §32.4, Bus error. An external START midway through an address is misplaced.
#[test]
fn unexpected_start_during_address_sets_berr() {
    let mut ip = I2cV2::new();
    let mut port = I2cPort::default();
    ip.write(CR1, CR1_PE | CR1_ERRIE, !0, Tick(0));
    ip.write(CR2, CR2_START | 0x42, !0, Tick(0));
    ip.sync(Tick(2), &mut port);
    mimop_stm32_common::ip::i2c_line::submit(
        std::slice::from_mut(&mut ip),
        mimop::board_io::I2cTransfer {
            bus: 1,
            address: 40,
            write: vec![],
            read: 0,
            restart: false,
            hz: 1,
        },
        Tick(6),
        2,
    )
    .unwrap();
    ip.sync(Tick(8), &mut port);
    assert_ne!(ip.isr() & ISR_BERR, 0);
    assert!(ip.er_irq_line());
    ip.write(ICR, ISR_BERR, !0, Tick(8));
    assert!(!ip.er_irq_line());
}

// RM0444 §32.4 figure 292 and §32.4.17 OVR. A late write is for the next byte.
#[test]
fn no_stretch_latches_tx_before_addr_interrupt() {
    use mimop_stm32_common::ip::i2c::I2cBus;
    for preload in [true, false] {
        let mut s = I2cV2::new();
        s.write(OAR1, 0x8050, !0, Tick(0));
        s.write(CR1, CR1_PE | CR1_NOSTRETCH | CR1_TXDMAEN, !0, Tick(0));
        if preload {
            s.write(TXDR, 42, !0, Tick(0));
        }
        s.start();
        assert!(s.address(40, true));
        assert_eq!(s.isr() & ISR_OVR != 0, !preload);
        assert!(s.tx_dma_request());
        s.write(ICR, ICR_ADDRCF, !0, Tick(1));
        s.write(TXDR, 7, !0, Tick(1));
        assert_eq!(I2cBus::read(&mut s), if preload { 42 } else { 255 });
        s.master_ack(true);
        assert_eq!(I2cBus::read(&mut s), 7);
        s.master_ack(false);
        assert!(!s.tx_dma_request());
    }
}
