use essiun_core::time::Tick;
use essiun_stm32f411::usart::{Usart, bit, reg};
#[test]
fn transmit_timeline_and_divider_latching() {
    let mut u = Usart::new();
    u.write(reg::BRR, 139, !0, Tick(0));
    u.write(reg::CR1, 0x2008, !0, Tick(0));
    u.write(reg::DR, 0x41, !0, Tick(0));
    assert_eq!(u.read(reg::SR, Tick(0)) & 0x80, 0);
    u.set_apb_divider(2, Tick(100));
    u.sync(Tick(1390));
    assert_eq!(u.read(reg::SR, Tick(1390)) & 0x80, 0x80);
    u.sync(Tick(4170));
    assert_eq!(u.take_tx()[0].end, Tick(4170));
}
#[test]
fn paced_receive_overrun_and_idle() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x2004, !0, Tick(0));
    assert!(u.push_rx(0x41, Tick(0)));
    assert!(u.push_rx(0x42, Tick(0)));
    u.sync(Tick(200));
    assert_ne!(u.read(reg::SR, Tick(200)) & (1 << 3), 0);
    assert_eq!(u.read(reg::DR, Tick(200)), 0x41);
    u.sync(Tick(300));
    assert_ne!(u.read(reg::SR, Tick(300)) & (1 << 4), 0)
}

#[test]
fn eie_with_dmar_raises_overrun_interrupt() {
    let mut u = Usart::new();
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    u.write(reg::CR3, bit::CR3_DMAR | 1, !0, Tick(0));
    u.inject_rx(0x41, Tick(0));
    assert!(!u.irq_line());
    u.inject_rx(0x42, Tick(0));
    assert_ne!(u.read(reg::SR, Tick(0)) & bit::SR_ORE, 0);
    assert!(u.irq_line());
}
#[test]
fn irq_dma_and_zero_baud() {
    let mut u = Usart::new();
    u.write(reg::CR1, 0x2008 | (1 << 7), !0, Tick(0));
    assert!(u.irq_line());
    u.write(reg::CR3, 1 << 7, !0, Tick(0));
    assert!(u.tx_dma_request());
    u.write(reg::DR, 0x33, !0, Tick(0));
    assert_eq!(u.next_event(), None)
}

#[test]
fn frame_formats_use_exact_half_bit_floor() {
    fn end(brr: u32, cr1_extra: u32, stop: u32) -> Tick {
        let mut u = Usart::new();
        u.write(reg::BRR, brr, !0, Tick(0));
        u.write(reg::CR2, stop << 12, !0, Tick(0));
        u.write(reg::CR1, 0x2008 | cr1_extra, !0, Tick(0));
        u.write(reg::DR, 0x1ab, !0, Tick(0));
        u.sync(Tick(10_000));
        u.take_tx()[0].end
    }
    assert_eq!(end(139, 0, 0), Tick(2780));
    assert_eq!(end(0x8b, 1 << 15, 0), Tick(1340));
    assert_eq!(end(139, 1 << 12, 0), Tick(3058));
    assert_eq!(end(139, 0, 2), Tick(3058));
    assert_eq!(end(139, 0, 1), Tick(2640));
    assert_eq!(end(139, 0, 3), Tick(2918));
}

#[test]
fn sr_clear_sequences_and_disabled_receive() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x200c, !0, Tick(0));
    u.inject_rx(0x55, Tick(1));
    u.inject_rx(0x66, Tick(2));
    assert_ne!(u.read(reg::SR, Tick(2)) & ((1 << 5) | (1 << 3)), 0);
    assert_eq!(u.read(reg::DR, Tick(2)), 0x55);
    assert_eq!(u.read(reg::SR, Tick(2)) & ((1 << 5) | (1 << 3)), 0);
    u.write(reg::CR1, 0x2008, !0, Tick(3));
    u.inject_rx(0x77, Tick(3));
    assert_eq!(u.read(reg::SR, Tick(3)) & (1 << 5), 0);
    u.write(reg::SR, 0, !0, Tick(3));
    assert_eq!(u.read(reg::SR, Tick(3)) & (1 << 7), 1 << 7);
}

#[test]
fn future_rx_enqueue_does_not_advance_time() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x2004, !0, Tick(0));
    assert!(u.push_rx(0x41, Tick(100)));
    assert_eq!(u.next_event(), Some(Tick(100)));
    u.write(reg::BRR, 20, !0, Tick(50));
    u.sync(Tick(299));
    assert_eq!(u.read(reg::SR, Tick(299)) & (1 << 5), 0);
    u.sync(Tick(300));
    assert_eq!(u.read(reg::DR, Tick(300)), 0x41);
}

#[test]
fn queued_rx_frames_follow_timestamp_then_push_order() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    assert!(u.push_rx(0x50, Tick(5000)));
    assert!(u.push_rx(0x41, Tick(100)));
    assert!(u.push_rx(0x42, Tick(100)));
    assert_eq!(u.next_event(), Some(Tick(100)));
    u.sync(Tick(200));
    assert_eq!(u.read(reg::DR, Tick(200)), 0x41);
    u.sync(Tick(300));
    assert_eq!(u.read(reg::DR, Tick(300)), 0x42);
    u.sync(Tick(5100));
    assert_eq!(u.read(reg::DR, Tick(5100)), 0x50);
}

#[test]
fn queued_rx_frame_latches_duration_when_it_starts() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x2004, !0, Tick(0));
    assert!(u.push_rx(0x41, Tick(0)));
    assert!(u.push_rx(0x42, Tick(0)));
    u.write(reg::BRR, 20, !0, Tick(50));
    u.sync(Tick(100));
    assert_eq!(u.read(reg::DR, Tick(100)), 0x41);
    assert_eq!(u.next_event(), Some(Tick(300)));
    u.sync(Tick(300));
    assert_eq!(u.read(reg::DR, Tick(300)), 0x42);
}

#[test]
fn transmitted_data_is_masked_to_frame_width() {
    let mut eight = Usart::new();
    eight.write(reg::BRR, 10, !0, Tick(0));
    eight.write(reg::CR1, 0x2008, !0, Tick(0));
    eight.write(reg::DR, 0x1ab, !0, Tick(0));
    eight.sync(Tick(200));
    assert_eq!(eight.take_tx()[0].data, 0xab);
    let mut nine = Usart::new();
    nine.write(reg::BRR, 10, !0, Tick(0));
    nine.write(reg::CR1, 0x3008, !0, Tick(0));
    nine.write(reg::DR, 0x1ab, !0, Tick(0));
    nine.sync(Tick(220));
    assert_eq!(nine.take_tx()[0].data, 0x1ab);
}

#[test]
fn txe_tc_and_ue_disable_timeline() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x2008, !0, Tick(0));
    assert_eq!(u.read(reg::SR, Tick(0)) & (1 << 6), 0);
    u.write(reg::DR, 0x41, !0, Tick(0));
    assert_eq!(u.read(reg::SR, Tick(0)) & (1 << 7), 0);
    u.sync(Tick(100));
    assert_eq!(u.read(reg::SR, Tick(100)) & ((1 << 7) | (1 << 6)), 1 << 7);
    u.write(reg::CR1, 1 << 3, !0, Tick(150));
    u.sync(Tick(200));
    assert_eq!(u.take_tx()[0].end, Tick(200));
    assert_ne!(u.read(reg::SR, Tick(200)) & (1 << 6), 0);
    u.write(reg::DR, 0x42, !0, Tick(200));
    assert_eq!(u.read(reg::SR, Tick(200)) & (1 << 6), 0);
    assert_eq!(u.next_event(), None);
}

#[test]
fn zero_brr_stalls_queued_receive_until_configured() {
    let mut u = Usart::new();
    u.write(reg::CR1, 0x2004, !0, Tick(0));
    assert!(u.push_rx(0x55, Tick(10)));
    assert_eq!(u.next_event(), None);
    u.write(reg::BRR, 10, !0, Tick(5));
    assert_eq!(u.next_event(), Some(Tick(10)));
    u.sync(Tick(110));
    assert_eq!(u.read(reg::DR, Tick(110)), 0x55);
}

#[test]
fn sr_write_zero_clears_only_rcw0_bits_and_rx_dma() {
    let mut u = Usart::new();
    u.write(reg::CR1, 0x2004 | (1 << 5), !0, Tick(0));
    u.write(reg::CR3, 1 << 6, !0, Tick(0));
    u.inject_rx(0x34, Tick(0));
    assert!(u.rx_dma_request());
    assert!(u.irq_line());
    u.write(reg::SR, 0, !0, Tick(0));
    assert_eq!(u.read(reg::SR, Tick(0)) & (1 << 5), 0);
    assert!(!u.rx_dma_request());
    u.inject_rx(0x35, Tick(0));
    u.write(reg::SR, !0, !0, Tick(0));
    assert_ne!(u.read(reg::SR, Tick(0)) & (1 << 5), 0);
}

#[test]
fn inject_rx_never_schedules_idle() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x2004, !0, Tick(0));
    u.inject_rx(0x34, Tick(0));
    u.sync(Tick(10_000));
    assert_eq!(u.read(reg::SR, Tick(10_000)) & (1 << 4), 0);
}

#[test]
fn received_data_uses_width_latched_at_frame_start() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, 0x2004, !0, Tick(0));
    u.push_rx(0x1ab, Tick(0));
    u.write(reg::CR1, 0x3004, !0, Tick(50));
    u.sync(Tick(100));
    assert_eq!(u.read(reg::DR, Tick(100)), 0xab);
    u.inject_rx(0x1ab, Tick(100));
    assert_eq!(u.read(reg::DR, Tick(100)), 0x1ab);
}

#[test]
fn queued_transmit_frames_start_at_predecessor_end() {
    let mut u = Usart::new();
    u.write(reg::BRR, 139, !0, Tick(0));
    u.write(reg::CR1, 0x2008, !0, Tick(0));
    u.write(reg::DR, b'A' as u32, !0, Tick(0));
    u.sync(Tick(1390));
    u.write(reg::DR, b'B' as u32, !0, Tick(1500));
    assert_eq!(u.read(reg::SR, Tick(1500)) & (1 << 7), 0);
    u.sync(Tick(4170));
    let tx = u.take_tx();
    assert_eq!(
        tx.iter().map(|f| (f.data, f.end)).collect::<Vec<_>>(),
        [(b'A' as u16, Tick(2780)), (b'B' as u16, Tick(4170))]
    );
}

#[test]
fn te_idle_frame_waits_for_nonzero_brr() {
    let mut u = Usart::new();
    u.write(reg::CR1, 0x2008, !0, Tick(0));
    u.write(reg::DR, b'A' as u32, !0, Tick(0));
    assert_eq!(u.next_event(), None);
    u.write(reg::BRR, 10, !0, Tick(50));
    assert_eq!(u.next_event(), Some(Tick(150)));
    u.sync(Tick(250));
    assert_eq!(u.take_tx()[0].end, Tick(250));
}

#[test]
fn idle_preamble_starts_for_each_enable_order() {
    for writes in [
        vec![bit::CR1_UE, bit::CR1_UE | bit::CR1_TE],
        vec![bit::CR1_TE, bit::CR1_UE | bit::CR1_TE],
        vec![bit::CR1_UE | bit::CR1_TE],
    ] {
        let mut usart = Usart::new();
        usart.write(reg::BRR, 10, !0, Tick(0));
        for value in writes {
            usart.write(reg::CR1, value, !0, Tick(0));
        }
        assert_eq!(usart.read(reg::SR, Tick(0)) & bit::SR_TC, 0);
        assert_eq!(usart.next_event(), Some(Tick(100)));
        usart.sync(Tick(100));
        assert_eq!(usart.read(reg::SR, Tick(100)) & bit::SR_TC, bit::SR_TC);
        assert!(usart.take_tx().is_empty());
    }
}

#[test]
fn clock_gate_defers_queued_tx_until_reenabled() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    u.sync(Tick(100));
    u.write(reg::DR, b'A' as u32, !0, Tick(100));
    u.write(reg::DR, b'B' as u32, !0, Tick(120));
    u.set_clock_enabled(false, Tick(150));
    u.sync(Tick(300));
    assert_eq!(
        u.take_tx()
            .iter()
            .map(|f| (f.data, f.end))
            .collect::<Vec<_>>(),
        [(b'A' as u16, Tick(200))]
    );
    assert_eq!(u.next_event(), None);
    u.set_clock_enabled(true, Tick(300));
    u.sync(Tick(400));
    assert_eq!(
        u.take_tx()
            .iter()
            .map(|f| (f.data, f.end))
            .collect::<Vec<_>>(),
        [(b'B' as u16, Tick(400))]
    );
}

#[test]
fn clock_gate_drops_paced_rx_starts() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    u.set_clock_enabled(false, Tick(10));
    u.push_rx(0x41, Tick(20));
    u.sync(Tick(200));
    u.set_clock_enabled(true, Tick(200));
    assert_eq!(u.read(reg::SR, Tick(200)) & bit::SR_RXNE, 0);
    assert_eq!(u.next_event(), None);
}

#[test]
fn enabling_receiver_mid_frame_drops_that_frame_but_preserves_wire_timing() {
    for initial_cr1 in [0, bit::CR1_UE] {
        let mut u = Usart::new();
        u.write(reg::BRR, 10, !0, Tick(0));
        u.write(reg::CR1, initial_cr1, !0, Tick(0));
        assert!(u.push_rx(0x41, Tick(0)));
        assert!(u.push_rx(0x42, Tick(0)));
        u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(50));
        u.sync(Tick(100));
        assert_eq!(u.read(reg::SR, Tick(100)) & bit::SR_RXNE, 0);
        assert_eq!(u.next_event(), Some(Tick(200)));
        u.sync(Tick(200));
        assert_eq!(u.read(reg::SR, Tick(200)) & bit::SR_RXNE, bit::SR_RXNE);
        assert_eq!(u.read(reg::DR, Tick(200)), 0x42);
    }
}

#[test]
fn clock_gate_at_frame_end_drops_paced_receive() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    assert!(u.push_rx(0x41, Tick(0)));
    u.set_clock_enabled(false, Tick(50));
    u.sync(Tick(100));
    u.set_clock_enabled(true, Tick(100));
    assert_eq!(u.read(reg::SR, Tick(100)) & bit::SR_RXNE, 0);
}

#[test]
fn clock_gate_at_frame_start_drops_paced_receive_without_advancing_next_frame() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    u.set_clock_enabled(false, Tick(0));
    assert!(u.push_rx(0x41, Tick(10)));
    assert!(u.push_rx(0x42, Tick(10)));
    u.set_clock_enabled(true, Tick(50));
    u.sync(Tick(110));
    assert_eq!(u.read(reg::SR, Tick(110)) & bit::SR_RXNE, 0);
    assert_eq!(u.next_event(), Some(Tick(210)));
    u.sync(Tick(210));
    assert_eq!(u.read(reg::DR, Tick(210)), 0x42);
}

#[test]
fn clock_gate_defers_idle_preamble() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.set_clock_enabled(false, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    u.write(reg::DR, b'A' as u32, !0, Tick(0));
    u.sync(Tick(100));
    assert_eq!(u.next_event(), None);
    u.set_clock_enabled(true, Tick(100));
    assert_eq!(u.next_event(), Some(Tick(200)));
    u.sync(Tick(300));
    assert_eq!(u.take_tx()[0].end, Tick(300));
}

#[test]
fn clearing_te_aborts_current_byte_and_leaves_tdr_pending() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    u.sync(Tick(100));
    u.write(reg::DR, 0x41, !0, Tick(100));
    u.write(reg::DR, 0x42, !0, Tick(120));
    u.write(reg::CR1, bit::CR1_UE, !0, Tick(150));
    assert_eq!(u.next_event(), None);
    assert_eq!(u.read(reg::SR, Tick(150)) & bit::SR_TC, 0);
    u.sync(Tick(300));
    assert!(u.take_tx().is_empty());
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(300));
    u.sync(Tick(500));
    assert_eq!(u.take_tx()[0].data, 0x42);
}

#[test]
fn clearing_ue_finishes_current_byte_and_stops_following_byte() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    u.sync(Tick(100));
    u.write(reg::DR, 0x41, !0, Tick(100));
    u.write(reg::DR, 0x42, !0, Tick(120));
    u.write(reg::CR1, bit::CR1_TE, !0, Tick(150));
    u.sync(Tick(300));
    assert_eq!(u.take_tx()[0].data, 0x41);
    assert_eq!(u.next_event(), None);
}

#[test]
fn clearing_te_aborts_idle_preamble_without_emitting_queued_data() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    u.write(reg::DR, 0x41, !0, Tick(10));
    u.write(reg::CR1, bit::CR1_UE, !0, Tick(50));
    u.sync(Tick(200));
    assert!(u.take_tx().is_empty());
    assert_eq!(u.next_event(), None);
    assert_eq!(u.read(reg::SR, Tick(200)) & bit::SR_TC, 0);
}

#[test]
fn clearing_te_after_completion_keeps_tc() {
    let mut u = Usart::new();
    u.write(reg::BRR, 10, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    u.write(reg::DR, 0x41, !0, Tick(0));
    u.sync(Tick(300));
    assert_ne!(u.read(reg::SR, Tick(300)) & bit::SR_TC, 0);
    u.write(reg::CR1, bit::CR1_UE, !0, Tick(300));
    assert_ne!(u.read(reg::SR, Tick(300)) & bit::SR_TC, 0);
}
