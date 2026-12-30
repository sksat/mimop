mod common;
use common::*;
use mimop::time::Tick;
use mimop_cortex_m::v7m::bus::PollBus;
use mimop_stm32h743::usart::UsartId::Usart3;
#[test]
fn vcp() {
    let mut b = bus();
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 556);
    w(&mut b, U, (1 << 29) | 73);
    w(&mut b, U + 40, 65);
    w(&mut b, U + 40, 66);
    assert!(!b.irq_line(39));
    assert_eq!(b.next_event(), Some(Tick(5560)));
    // TE emits an idle frame before the first data frame.
    b.sync(Tick(16680));
    assert!(b.irq_line(39));
    let frames = b.usart_mut(Usart3).take_tx();
    assert_eq!(
        frames.iter().map(|f| (f.data, f.end.0)).collect::<Vec<_>>(),
        [(65, 11120), (66, 16680)]
    );
    w(&mut b, U + 32, 64);
    assert!(!b.irq_line(39));
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn independent_kernel() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R, 0x1050081);
    w(&mut b, R + 16, 3);
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 556);
    for (mux, t) in [(0, 22240), (3, 34750), (4, 556000)] {
        w(&mut b, R + 0x54, mux);
        assert_eq!(b.usart(Usart3).frame_ticks(), Some(t));
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn apb_ratio_is_exact_even_when_hz_is_fractional() {
    let mut b = bus();
    w(&mut b, R + 24, 15);
    w(&mut b, R + 28, 7 << 4);
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 556);
    assert_eq!(b.usart(Usart3).frame_ticks(), Some(5560 * 512 * 16));
}
#[test]
fn apb2_and_rdr_side_effect() {
    use mimop::bus::AccessWidth::Word;
    use mimop_stm32h743::usart::UsartId::Usart6;
    let mut b = bus();
    let a = Usart6.base();
    w(&mut b, R, 0x81);
    w(&mut b, R + 0x54, 4 << 3);
    w(&mut b, R + 0xf0, 32);
    w(&mut b, a + 12, 100);
    w(&mut b, a + 44, 1);
    w(&mut b, a, 37);
    assert_eq!(b.usart(Usart6).frame_ticks(), Some(32000));
    b.usart_mut(Usart6).inject_rx(0x55, Tick(0));
    assert!(b.irq_line(71));
    assert_eq!(b.poll_value(a + 36, Word, Tick(0)), None);
    assert_eq!(b.read8(&(), a + 36).unwrap(), 0x55);
    assert!(!b.irq_line(71));
    w(&mut b, R + 0x98, 32);
    w(&mut b, R + 0x98, 0);
    assert_eq!(r(&mut b, a + 12), 0);
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn reserved_prescaler_halts() {
    let mut b = bus();
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 44, 12);
    halt(&mut b, "PRESC");
}

#[test]
fn instance_modes() {
    use mimop_stm32h743::usart::{UsartId::*, bit::*, reg};
    let b = bus();
    for id in mimop_stm32h743::usart::UsartId::ALL {
        let u = b.usart(id);
        let full = matches!(id, Usart1 | Usart2 | Usart3 | Usart6);
        assert_eq!(u.writable_mask(reg::CR2) & CR2_CLKEN != 0, full);
        assert_eq!(u.writable_mask(reg::CR3) & CR3_SCEN != 0, full);
        assert_eq!(u.writable_mask(reg::RTOR) != 0, id != Lpuart1);
        assert_ne!(u.writable_mask(reg::CR3) & CR3_HDSEL, 0);
        assert_ne!(u.writable_mask(reg::CR3) & CR3_DEM, 0);
    }
}

#[test]
fn de_releases_after_stop_and_ck_reaches_pd10() {
    use mimop_stm32h743::gpio::{PinDrive, PortId::D, reg};
    let mut b = bus();
    {
        let mut p = b.gpio_mut(D);
        p.write(reg::AFRH, 7 << 8 | 7 << 16, !0);
        p.write(reg::MODER, 2 << 20 | 2 << 24, !0);
    }
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 16);
    w(&mut b, U + 8, 1 << 14);
    w(&mut b, U, 9 | 3 << 16);
    w(&mut b, U + 40, 1);
    b.sync(Tick(320));
    assert_eq!(b.gpio(D).drive()[12], PinDrive::High);
    b.sync(Tick(323));
    assert_eq!(b.gpio(D).drive()[12], PinDrive::Low);
    w(&mut b, U, 0);
    w(&mut b, U + 8, 0);
    w(&mut b, U + 4, 1 << 11);
    w(&mut b, U, 9);
    w(&mut b, U + 40, 1);
    b.sync(Tick(507));
    assert_eq!(b.gpio(D).drive()[10], PinDrive::High);
    b.sync(Tick(515));
    assert_eq!(b.gpio(D).drive()[10], PinDrive::Low);
}

#[test]
fn flow_control() {
    for depth in [1, 8] {
        let mut b = bus();
        let d = 0x58020c00;
        w(&mut b, R + 0xe0, 8);
        w(&mut b, R + 0xe8, 1 << 18);
        w(&mut b, d + 36, 0x77 << 12);
        w(&mut b, d, 10 << 22);
        w(&mut b, U + 12, 16);
        w(&mut b, U + 8, 0x700);
        w(&mut b, U, 13 | if depth == 8 { 1 << 29 } else { 0 });
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, U + 28) & 0x600, 0x400);
        w(&mut b, U + 40, 65);
        b.sync(Tick(200));
        w(&mut b, U + 40, 66);
        w(&mut b, d + 12, 1 << 22);
        assert_eq!(r(&mut b, U + 28) & 0x600, 0x200);
        assert!(b.irq_line(39));
        w(&mut b, U + 32, 512);
        assert!(!b.irq_line(39));
        b.sync(Tick(600));
        assert_eq!(b.usart_mut(Usart3).take_tx().len(), 1);
        w(&mut b, d + 36, 7 << 16);
        assert!(b.irq_line(39));
        b.sync(Tick(760));
        assert_eq!(b.usart_mut(Usart3).take_tx()[0].data, 66);
        for i in 0..depth {
            assert_eq!(r(&mut b, d + 16) & 4096, 0);
            b.usart_mut(Usart3).inject_rx(i, Tick(760));
            b.sync(Tick(760));
        }
        assert_ne!(r(&mut b, d + 16) & 4096, 0);
        r(&mut b, U + 36);
        assert_eq!(r(&mut b, d + 16) & 4096, 0);
    }
}

#[test]
fn host_mux_before_usart_clock_routes_cts_and_rts() {
    use mimop_stm32h743::gpio::{PinDrive, PortId, reg};
    use mimop_stm32h743::usart::bit::*;
    let mut b = bus();
    {
        let mut port = b.gpio_mut(PortId::D);
        port.set_external(11, Some(true));
        port.write(reg::AFRH, 0x77 << 12, !0);
        port.write(reg::MODER, 10 << 22, !0);
    }
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 16);
    w(&mut b, U + 8, CR3_RTSE | CR3_CTSE | CR3_CTSIE);
    w(&mut b, U, CR1_UE | CR1_RE | CR1_TE);
    assert_eq!(b.gpio(PortId::D).drive()[12], PinDrive::Low);
    assert_eq!(r(&mut b, U + 28) & (ISR_CTS | ISR_CTSIF), 0);
    b.gpio_mut(PortId::D).write(reg::MODER, 0, !0);
    assert_eq!(b.gpio(PortId::D).drive()[12], PinDrive::Undriven);
    assert!(b.irq_line(Usart3.irq()));
}

#[test]
fn swapped_shared_wire_reaches_pd9_and_vcd() {
    use mimop::record::{
        signal::{SignalKind, Value},
        vcd::{reader::VcdCapture, writer::VcdWriter},
    };
    use mimop_stm32h743::gpio::{PinDrive, PortId::D, reg};
    let mut b = bus();
    {
        let mut p = b.gpio_mut(D);
        p.write(reg::AFRH, 0x77, !0);
        p.write(reg::MODER, 10 << 16, !0);
    }
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 16);
    w(&mut b, U + 4, 1 << 15);
    w(&mut b, U + 8, 8);
    w(&mut b, U, 13);
    b.usart_mut(Usart3).observe_wire();
    w(&mut b, U + 40, 0x55);
    assert!(!b.push_rx_on_pin(D, 8, 0xf0, Tick(160)));
    assert!(b.push_rx_on_pin(D, 9, 0xf0, Tick(160)));
    let mut bytes = vec![];
    let mut v = VcdWriter::new(&mut bytes, "h743", 1_000_000, &[SignalKind::Pad(57)], &[]).unwrap();
    v.begin(&[Value::Z]).unwrap();
    for tick in (160..=320).step_by(16) {
        b.sync(Tick(tick));
        let drive = b.gpio(D).drive();
        assert_eq!(drive[8], PinDrive::Undriven);
        let value = match drive[9] {
            PinDrive::High => Value::V1,
            PinDrive::Low => Value::V0,
            _ => Value::Z,
        };
        v.change(tick, 0, value).unwrap();
    }
    v.finish(320).unwrap();
    let wave = VcdCapture::parse_bytes(&bytes).unwrap();
    for (t, level) in [(160, Value::V0), (176, Value::V1), (320, Value::Z)] {
        assert!(
            wave.changes.iter().any(
                |c| c.time as u128 * wave.timescale_fs == t * 1_000_000_000 && c.value == level
            )
        );
    }
    assert_eq!(r(&mut b, U + 36), 0x50);
}
