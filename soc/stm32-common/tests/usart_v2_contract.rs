use mimop::{fault::UartLineError, time::Tick};
use mimop_stm32_common::ip::usart_v2::{UsartV2, UsartV2Capabilities, UsartV2Instance, bit, reg};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Id {
    Full,
    Basic,
    Lp,
    Flow,
}
impl UsartV2Instance for Id {
    fn stop_wakeup(self) -> bool {
        true
    }
    fn capabilities(self) -> UsartV2Capabilities {
        match self {
            Self::Full => UsartV2Capabilities::FULL,
            Self::Basic => UsartV2Capabilities::BASIC,
            Self::Lp => UsartV2Capabilities::LP,
            Self::Flow => UsartV2Capabilities {
                flow_control: true,
                ..UsartV2Capabilities::FULL
            },
        }
    }
}
fn uart(id: Id, brr: u32, cr1: u32) -> UsartV2<Id> {
    let mut u = UsartV2::new(id);
    u.write(reg::BRR, brr, !0, Tick(0));
    u.write(reg::CR1, cr1, !0, Tick(0));
    u
}
#[test]
fn timing_presc_over8_and_lp() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_TE);
    assert_eq!(u.frame_ticks(), Some(160));
    u.write(reg::TDR, 0x41, !0, Tick(0));
    assert_eq!(u.next_event(), Some(Tick(160)));
    u.sync(Tick(160));
    assert!(u.take_tx().is_empty()); // TE idle preamble
    assert_eq!(u.next_event(), Some(Tick(320)));
    u.sync(Tick(320));
    assert_eq!(u.take_tx()[0].end, Tick(320));
    let mut u = uart(Id::Full, 0x20, 0);
    u.write(reg::PRESC, 2, !0, Tick(0)); // /4
    assert_eq!(u.frame_ticks(), Some(1280));
    u.write(reg::CR1, bit::CR1_OVER8, !0, Tick(0));
    assert_eq!(u.frame_ticks(), Some(640));
    let u = uart(Id::Lp, 0x300, 0);
    assert_eq!(u.frame_ticks(), Some(30));
    assert_eq!(uart(Id::Lp, 0x2ff, 0).frame_ticks(), None);
}
#[test]
fn parity_occupies_configured_word_msb() {
    // RM0444 USART character description: PCE replaces the word MSB with parity.
    for (word, payload_mask) in [(bit::CR1_M1, 0x3f), (0, 0x7f), (bit::CR1_M0, 0xff)] {
        let mut u = uart(
            Id::Full,
            16,
            bit::CR1_UE | bit::CR1_TE | bit::CR1_RE | bit::CR1_PCE | word,
        );
        let word_bits = if word == bit::CR1_M1 {
            7
        } else if word == bit::CR1_M0 {
            9
        } else {
            8
        };
        assert_eq!(u.frame_ticks(), Some(16 * (word_bits + 2)));
        u.write(reg::TDR, 0x1ff, !0, Tick(0));
        u.sync(Tick(16 * (word_bits + 2)));
        u.sync(Tick(32 * (word_bits + 2)));
        assert_eq!(u.take_tx()[0].data, payload_mask);
        u.inject_rx(0x1ff, Tick(32 * (word_bits + 2)));
        let received_mask = (1u32 << word_bits) - 1;
        assert_eq!(u.read(reg::RDR, Tick(32 * (word_bits + 2))), received_mask);
    }
}
#[test]
fn tx_flags_and_dma() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_TE | bit::CR1_TCIE);
    assert!(!u.irq_line());
    u.write(reg::ICR, bit::ICR_TCCF, !0, Tick(0));
    assert!(!u.irq_line());
    u.write(reg::CR3, bit::CR3_DMAT, !0, Tick(0));
    u.write(reg::TDR, 0x42, !0, Tick(0));
    assert!(!u.tx_dma_request());
    u.sync(Tick(160));
    assert!(u.tx_dma_request());
    assert_eq!(u.read(reg::ISR, Tick(160)) & bit::ISR_TC, 0);
    u.sync(Tick(320));
    assert_ne!(u.read(reg::ISR, Tick(320)) & bit::ISR_TC, 0);
    assert_eq!(u.take_tx()[0].data, 0x42);
}
#[test]
fn rx_overrun_idle_and_dma() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_RE | bit::CR1_RXNEIE);
    u.write(reg::CR3, bit::CR3_DMAR, !0, Tick(0));
    assert!(u.push_rx(0x41, Tick(0)));
    u.sync(Tick(160));
    assert!(u.rx_dma_request() && u.irq_line());
    assert!(u.push_rx_error(0x42, UartLineError::Framing, Tick(160)));
    u.sync(Tick(320));
    assert_ne!(u.read(reg::ISR, Tick(320)) & bit::ISR_ORE, 0);
    assert_eq!(u.read(reg::RDR, Tick(320)), 0x41);
    assert!(!u.rx_dma_request());
    u.sync(Tick(480));
    assert_ne!(u.read(reg::ISR, Tick(480)) & bit::ISR_IDLE, 0);
    u.write(reg::ICR, bit::ICR_ORECF | bit::ICR_IDLECF, !0, Tick(480));
    assert_eq!(
        u.read(reg::ISR, Tick(480)) & (bit::ISR_ORE | bit::ISR_IDLE),
        0
    );
    u.write(reg::CR3, bit::CR3_OVRDIS, !0, Tick(480));
    u.inject_rx(1, Tick(480));
    u.inject_rx(2, Tick(480));
    assert_eq!(u.read(reg::ISR, Tick(480)) & bit::ISR_ORE, 0);
    assert_eq!(u.read(reg::RDR, Tick(480)), 1);
}
#[test]
fn fifo_and_basic_masks() {
    let mut u = uart(Id::Full, 16, 0);
    u.write(
        reg::CR1,
        bit::CR1_FIFOEN | bit::CR1_UE | bit::CR1_RE,
        !0,
        Tick(0),
    );
    assert_eq!(u.unsupported(), None);
    for n in 0..8 {
        u.inject_rx(n, Tick(0));
    }
    assert_ne!(u.read(reg::ISR, Tick(0)) & bit::ISR_RXFF, 0);
    assert_eq!(u.read(reg::ISR, Tick(0)) & bit::ISR_RXFNE, bit::ISR_RXFNE);
    assert_eq!(u.read(reg::RDR, Tick(0)), 0);
    assert_eq!(u.read(reg::ISR, Tick(0)) & bit::ISR_RXFF, 0);
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    assert_eq!(u.unsupported(), Some("FIFOEN requires UE=0"));
    let mut basic = uart(Id::Basic, 16, 0);
    basic.write(reg::CR1, bit::CR1_FIFOEN, !0, Tick(0));
    basic.write(reg::PRESC, 4, !0, Tick(0));
    assert_eq!(basic.config(reg::CR1).unwrap() & bit::CR1_FIFOEN, 0);
    assert_eq!(basic.config(reg::PRESC), None);
}
#[test]
fn unsupported_features_and_error_irq() {
    let mut u = uart(
        Id::Full,
        16,
        bit::CR1_UE | bit::CR1_RE | bit::CR1_PCE | bit::CR1_PEIE,
    );
    assert!(u.push_rx_error(0x22, UartLineError::Parity, Tick(0)));
    u.sync(Tick(176));
    assert!(u.irq_line());
    u.write(reg::ICR, bit::ICR_PECF, !0, Tick(176));
    assert!(!u.irq_line());
    u.write(reg::CR2, bit::CR2_CLKEN, !0, Tick(176));
    assert_eq!(u.unsupported(), None);
}

#[test]
fn back_to_back_frames_keep_tc_low_until_final_end() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_TE | bit::CR1_FIFOEN);
    u.write(reg::TDR, 1, !0, Tick(0));
    u.sync(Tick(160));
    u.write(reg::TDR, 2, !0, Tick(160));
    u.write(reg::TDR, 3, !0, Tick(161));
    u.sync(Tick(320));
    assert_eq!(u.read(reg::ISR, Tick(320)) & bit::ISR_TC, 0);
    u.sync(Tick(480));
    assert_eq!(u.read(reg::ISR, Tick(480)) & bit::ISR_TC, 0);
    u.sync(Tick(640));
    assert_ne!(u.read(reg::ISR, Tick(640)) & bit::ISR_TC, 0);
    assert_eq!(
        u.take_tx().iter().map(|f| f.end).collect::<Vec<_>>(),
        vec![Tick(320), Tick(480), Tick(640)]
    );
}

#[test]
fn fifo_threshold_interrupts_follow_occupancy() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_RE | bit::CR1_FIFOEN);
    u.write(
        reg::CR3,
        bit::CR3_RXFTIE | bit::CR3_TXFTIE | (2 << 25) | (5 << 29),
        !0,
        Tick(0),
    );
    assert_ne!(u.read(reg::ISR, Tick(0)) & bit::ISR_TXFT, 0);
    assert!(u.irq_line());
    for n in 0..4 {
        u.inject_rx(n, Tick(0));
    }
    assert_ne!(u.read(reg::ISR, Tick(0)) & bit::ISR_RXFT, 0);
    for _ in 0..6 {
        u.write(reg::TDR, 0x55, !0, Tick(0));
    }
    assert_eq!(u.read(reg::ISR, Tick(0)) & bit::ISR_TXFT, 0);
    u.write(
        reg::CR3,
        bit::CR3_RXFTIE | (2 << 25) | (5 << 29),
        !0,
        Tick(0),
    );
    for _ in 0..3 {
        u.read(reg::RDR, Tick(0));
    }
    assert!(!u.irq_line());
}

#[test]
fn divider_and_enable_changes_latch_active_frame() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_TE | bit::CR1_FIFOEN);
    u.write(reg::TDR, 1, !0, Tick(0));
    u.sync(Tick(160));
    u.write(reg::TDR, 2, !0, Tick(160));
    u.set_apb_divider(2, Tick(200));
    u.write(reg::CR1, bit::CR1_TE | bit::CR1_FIFOEN, !0, Tick(210));
    u.sync(Tick(320));
    assert_eq!(u.take_tx()[0].end, Tick(320));
    assert_eq!(u.read(reg::ISR, Tick(320)) & bit::ISR_TC, 0);
    assert_eq!(u.next_event(), None);
    u.write(
        reg::CR1,
        bit::CR1_UE | bit::CR1_TE | bit::CR1_FIFOEN,
        !0,
        Tick(320),
    );
    assert_eq!(u.next_event(), Some(Tick(640)));
    u.sync(Tick(640));
    assert_eq!(u.next_event(), Some(Tick(960)));
    u.sync(Tick(960));
    assert_eq!(u.take_tx()[0].end, Tick(960));
}
#[test]
fn te_clear_aborts_active_frame() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_TE);
    u.write(reg::TDR, 0x55, !0, Tick(0));
    u.sync(Tick(160));
    u.write(reg::CR1, bit::CR1_UE, !0, Tick(200));
    u.sync(Tick(500));
    assert!(u.take_tx().is_empty());
    assert_eq!(u.read(reg::ISR, Tick(500)) & bit::ISR_TC, 0);
}

#[test]
fn interrupt_enables_match_their_status_sources() {
    let mut u = uart(Id::Full, 16, 0);
    u.write(reg::CR1, bit::CR1_TXEIE, !0, Tick(0));
    assert!(u.irq_line());
    u.write(reg::CR1, bit::CR1_FIFOEN | bit::CR1_TXFEIE, !0, Tick(0));
    assert!(u.irq_line());
    u.write(
        reg::CR1,
        bit::CR1_FIFOEN | bit::CR1_UE | bit::CR1_RE | bit::CR1_RXFFIE,
        !0,
        Tick(0),
    );
    for n in 0..8 {
        u.inject_rx(n, Tick(0));
    }
    assert!(u.irq_line());
    u.write(reg::RQR, bit::RQR_RXFRQ, !0, Tick(0));
    assert!(!u.irq_line());
    u.write(
        reg::CR1,
        bit::CR1_FIFOEN | bit::CR1_UE | bit::CR1_RE | bit::CR1_IDLEIE,
        !0,
        Tick(0),
    );
    assert!(u.push_rx(0x21, Tick(0)));
    u.sync(Tick(320));
    assert!(u.irq_line());
    u.write(reg::ICR, bit::ICR_IDLECF, !0, Tick(320));
    assert!(!u.irq_line());
    u.write(
        reg::CR1,
        bit::CR1_FIFOEN | bit::CR1_UE | bit::CR1_RE,
        !0,
        Tick(320),
    );
    u.write(reg::CR3, bit::CR3_EIE, !0, Tick(320));
    assert!(u.push_rx_error(0x22, UartLineError::Noise, Tick(320)));
    u.sync(Tick(480));
    assert!(u.irq_line());
    u.write(reg::ICR, bit::ICR_NCF, !0, Tick(480));
    assert!(!u.irq_line());
}

#[test]
fn byte_lanes_merge_only_selected_bytes() {
    let mut u = UsartV2::new(Id::Full);
    u.write(reg::BRR, 0xabcd, !0, Tick(0));
    u.write(reg::BRR, 0x1200, 0xff00, Tick(0));
    assert_eq!(u.config(reg::BRR), Some(0x12cd));
    u.write(reg::PRESC, 0xff, 0xff00, Tick(0));
    assert_eq!(u.config(reg::PRESC), Some(0));
}

#[test]
fn invalid_format_encodings_are_diagnosed() {
    let mut u = uart(Id::Full, 0x18, 0);
    u.write(reg::CR1, bit::CR1_OVER8, !0, Tick(0));
    assert_eq!(u.unsupported(), Some("OVER8 BRR bit 3"));
    let mut u = uart(Id::Lp, 0x300, 0);
    u.write(reg::PRESC, 12, !0, Tick(0));
    assert_eq!(u.unsupported(), Some("reserved PRESC encoding"));
}

#[test]
fn stop_wus_selects_start_or_rxne_and_wucf_acknowledges() {
    for (wus, due) in [(2, 4), (3, 164)] {
        let mut u = uart(Id::Full, 16, 7);
        u.write(reg::CR3, (wus << 20) | (1 << 22), !0, Tick(0));
        assert!(u.unsupported().is_none());
        u.set_stop_mode(true);
        assert!(u.push_rx(42, Tick(4)));
        u.sync(Tick(due - 1));
        assert!(!u.wake_irq());
        u.sync(Tick(due));
        assert!(u.wake_irq());
        assert_ne!(u.peek(reg::ISR).unwrap() & (1 << 20), 0);
        u.write(reg::ICR, 1 << 20, !0, Tick(due));
        assert!(!u.wake_irq());
    }
}

#[test]
fn gated_start_is_lost_but_a_pre_stop_shift_resumes() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_RE);
    u.set_clock_enabled(false, Tick(0));
    assert!(u.push_rx(42, Tick(0)));
    assert!(u.push_rx_error(42, UartLineError::Framing, Tick(0)));
    assert_eq!(u.next_event(), None);
    u.skip_gated_interval(Tick(100));
    u.set_clock_enabled(true, Tick(100));
    assert!(u.push_rx(43, Tick(100)));
    u.set_clock_enabled(false, Tick(150));
    u.skip_gated_interval(Tick(250));
    u.set_clock_enabled(true, Tick(250));
    assert_eq!(u.next_event(), Some(Tick(360)));
    assert_eq!(u.read(reg::RDR, Tick(360)), 43);
}

#[test]
fn zero_kernel_rate_does_not_replay_a_start_on_same_tick_wake() {
    let mut u = uart(Id::Full, 16, bit::CR1_UE | bit::CR1_RE);
    u.set_kernel_ratio(4_000_000, 0);
    assert!(u.push_rx_error(42, UartLineError::Framing, Tick(0)));
    assert!(u.push_rx(43, Tick(1)));
    u.set_kernel_ratio(4_000_000, 4_000_000);
    u.sync(Tick(0));
    assert_eq!(u.next_event(), Some(Tick(1)));
    assert_eq!(u.read(reg::RDR, Tick(161)), 43);
}

#[test]
fn hardware_flow_control_requires_opt_in() {
    for id in [Id::Full, Id::Basic, Id::Lp] {
        for bit in [bit::CR3_RTSE, bit::CR3_CTSE, bit::CR3_CTSIE] {
            let mut u = UsartV2::new(id);
            assert_eq!(u.peek(reg::ISR).unwrap() & bit::ISR_CTS, 0);
            u.write(reg::CR3, bit, !0, Tick(0));
            assert_eq!(u.unsupported(), Some("hardware flow control"));
        }
    }
}

#[test]
fn cts_edge_drives_interrupt() {
    let mut u = uart(Id::Flow, 16, 0);
    u.write(reg::CR3, bit::CR3_CTSE | bit::CR3_CTSIE, !0, Tick(0));
    assert!(u.sample_cts(true, Tick(0)));
    assert!(u.irq_line());
    assert!(u.cts_irq());
    u.write(reg::ICR, bit::ISR_CTSIF, !0, Tick(0));
    assert!(!u.cts_irq());
}

#[test]
fn fractional_stop_and_wire_parity() {
    for (stop, ticks) in [(1, 136), (3, 152)] {
        let mut u = uart(Id::Full, 16, bit::CR1_M1 | bit::CR1_PCE | bit::CR1_PEIE | 5);
        u.write(reg::CR2, stop << 12, !0, Tick(0));
        assert_eq!(u.frame_ticks(), Some(ticks));
        assert_eq!(u.encode_word(1), 65);
        u.write(reg::CR3, bit::CR3_DMAR | 1 << 13, !0, Tick(0));
        u.push_rx(1, Tick(0));
        u.sync(Tick(ticks));
        assert!(u.irq_line());
        assert!(!u.rx_dma_request());
        u.write(reg::ICR, 1, !0, Tick(ticks));
        assert!(u.rx_dma_request());
    }
}
#[test]
fn match_and_mute() {
    let mut u = uart(Id::Full, 16, 5 | 1 << 13 | 1 << 11 | bit::CR1_CMIE);
    u.write(reg::CR2, 0x42000010, !0, Tick(0));
    u.write(reg::RQR, 4, !0, Tick(0));
    u.inject_rx(1, Tick(0));
    assert_eq!(u.peek(reg::ISR).unwrap() & 32, 0);
    u.inject_rx(0xc2, Tick(0));
    assert!(u.irq_line());
    u.write(reg::ICR, 1 << 17, !0, Tick(0));
    assert!(!u.irq_line());
}

#[test]
fn timed_line_requests() {
    let mut u = uart(Id::Full, 16, 13 | 1 << 26);
    u.write(reg::RTOR, 3, !0, Tick(0));
    u.write(reg::CR2, 1 << 23, !0, Tick(0));
    u.push_rx(1, Tick(0));
    u.sync(Tick(207));
    assert!(!u.irq_line());
    u.sync(Tick(208));
    assert!(u.irq_line());
    u.write(reg::ICR, 1 << 11, !0, Tick(208));
    assert!(!u.irq_line());
    let mut u = uart(Id::Full, 0, 5);
    u.write(reg::CR2, 7 << 20, !0, Tick(0));
    u.push_timed_rx(0x55, 32, Tick(10));
    u.sync(Tick(330));
    assert_eq!(u.config(reg::BRR), Some(32));
    assert_eq!(u.read(reg::RDR, Tick(330)), 0x55);
    let mut u = uart(Id::Full, 16, 13);
    u.write(reg::CR2, bit::CR2_LINEN | 96, !0, Tick(0));
    u.push_break(Tick(10), 175);
    u.sync(Tick(185));
    assert!(!u.irq_line());
    u.push_break(Tick(200), 176);
    u.sync(Tick(376));
    assert!(u.irq_line());
    u.write(reg::RQR, 2, !0, Tick(376));
    assert_eq!(u.next_event(), Some(Tick(584)));
}

use mimop_stm32_common::ip::usart_v2::WireEvent;
#[test]
fn single_wire_collision() {
    let mut u = uart(Id::Full, 16, 13);
    u.observe_wire();
    u.write(reg::CR3, 8, !0, Tick(0));
    u.write(reg::TDR, 0x55, !0, Tick(0));
    u.push_rx(0xf0, Tick(160));
    u.sync(Tick(320));
    assert_eq!(u.read(reg::RDR, Tick(320)), 0x50);
    assert!(
        u.take_wire_events()
            .contains(&WireEvent::Release(Tick(320)))
    );
}
#[test]
fn de_window() {
    let mut u = uart(Id::Full, 16, 9 | 2 << 21 | 3 << 16);
    u.observe_wire();
    u.write(reg::CR3, 1 << 14, !0, Tick(0));
    u.write(reg::TDR, 65, !0, Tick(0));
    u.sync(Tick(325));
    assert_eq!(u.take_tx()[0].end, Tick(322));
    let trace = u.take_wire_events();
    assert!(trace.contains(&WireEvent::De(Tick(160), true)));
    assert!(trace.contains(&WireEvent::De(Tick(325), false)));
}
#[test]
fn clocked_peer() {
    let mut u = uart(Id::Full, 16, 13);
    u.observe_wire();
    u.write(reg::CR2, 1 << 11 | 1 << 8, !0, Tick(0));
    u.clock_reply(0x42);
    u.write(reg::TDR, 65, !0, Tick(0));
    u.sync(Tick(320));
    assert_eq!(
        u.take_wire_events()
            .iter()
            .filter(|e| matches!(e, WireEvent::Ck(..)))
            .count(),
        16
    );
    assert_eq!(u.read(reg::RDR, Tick(320)), 66);
}
#[test]
fn card_retry() {
    let mut u = uart(Id::Full, 16, 9);
    u.write(reg::CR3, 0x30 | 1 << 17, !0, Tick(0));
    u.write(reg::GTPR, 2 << 8, !0, Tick(0));
    u.write(reg::TDR, 65, !0, Tick(0));
    u.nack_at(Tick(310));
    u.sync(Tick(544));
    assert_eq!(
        u.take_tx().iter().map(|f| f.end).collect::<Vec<_>>(),
        [Tick(320), Tick(512)]
    );
    assert_ne!(u.read(reg::ISR, Tick(544)) & 64, 0);
}

#[test]
fn irda_preserves_frame_rate_in_low_power_mode() {
    let mut u = uart(Id::Full, 32, 13);
    u.write(reg::GTPR, 7, !0, Tick(0));
    u.write(reg::CR3, 6, !0, Tick(0));
    u.write(reg::TDR, 0x5a, !0, Tick(0));
    u.sync(Tick(640));
    assert_eq!(u.take_tx()[0].data, 0x5a);
    assert_eq!(u.unsupported(), None);
}

#[test]
fn break_requested_during_idle_waits_for_the_boundary() {
    let mut u = uart(Id::Full, 16, 9);
    u.observe_wire();
    u.write(reg::CR2, bit::CR2_LINEN, !0, Tick(0));
    u.write(reg::RQR, 2, !0, Tick(10));
    u.sync(Tick(368));
    assert_eq!(
        u.take_wire_events(),
        [
            WireEvent::Tx(Tick(160), false),
            WireEvent::Break {
                at: Tick(160),
                low: 208
            },
            WireEvent::Release(Tick(368))
        ]
    );
    assert_eq!(u.config(reg::ISR).unwrap() & bit::ISR_SBKF, 0);
}

#[test]
fn card_completion_precedes_guard_and_block_end() {
    let mut u = uart(Id::Full, 16, 13 | 1 << 27);
    u.write(reg::CR3, bit::CR3_SCEN | bit::CR3_TCBGTIE, !0, Tick(0));
    u.write(reg::GTPR, 2 << 8, !0, Tick(0));
    u.write(reg::RTOR, 2 << 24, !0, Tick(0));
    u.write(reg::TDR, 1, !0, Tick(0));
    u.sync(Tick(320));
    assert!(u.irq_line());
    assert_eq!(u.config(reg::ISR).unwrap() & bit::ISR_TC, 0);
    u.write(reg::ICR, bit::ICR_TCBGTCF, !0, Tick(320));
    assert!(!u.irq_line());
    // RM0444 §33.5.17 includes the prologue and LRC in BLEN + 4.
    for n in 1..=6 {
        assert!(!u.irq_line());
        u.inject_rx(n, Tick(352));
        u.read(reg::RDR, Tick(352));
    }
    assert!(u.irq_line());
    u.write(reg::ICR, bit::ISR_EOBF, !0, Tick(353));
    assert!(!u.irq_line());
}

#[test]
fn active_low_rs485_peer_only_accepts_enabled_words() {
    let mut u = uart(Id::Full, 16, 9 | 1 << 21 | 1 << 16);
    u.observe_wire();
    u.write(reg::CR3, bit::CR3_DEM | bit::CR3_DEP, !0, Tick(0));
    u.write(reg::TDR, 65, !0, Tick(0));
    u.write(reg::TDR, 66, !0, Tick(200));
    u.sync(Tick(500));
    let mut enabled = false;
    let mut words = vec![];
    let mut edges = vec![];
    for event in u.take_wire_events() {
        match event {
            WireEvent::De(t, level) => {
                enabled = !level;
                edges.push(t);
            }
            WireEvent::Drive(_, word) if enabled => words.push(word),
            _ => {}
        }
    }
    assert_eq!(words, [65, 66]);
    assert_eq!(edges, [Tick(160), Tick(482)]);
}

#[test]
fn clock_sample_loopback_and_inversion() {
    for phase in [0, bit::CR2_CPHA] {
        let mut u = uart(Id::Full, 16, 13);
        u.write(
            reg::CR2,
            bit::CR2_CLKEN | phase | bit::CR2_CPOL | bit::CR2_LBCL | bit::CR2_MSBFIRST | 1 << 18,
            !0,
            Tick(0),
        );
        u.clock_peer(|_, tx| tx);
        assert_eq!(u.encode_word(1), 0x7f);
        u.write(reg::TDR, 1, !0, Tick(0));
        assert_eq!(u.read(reg::RDR, Tick(320)), 1);
    }
}

// RM0444 §33.8 USART_ISR, ABRF also indicates unsuccessful completion.
#[test]
fn auto_baud_rejects_bad_patterns_and_rearms() {
    for (mode, pattern) in [(0, 1), (1, 0xfd), (2, 0x7f), (3, 0x55)] {
        let mut u = uart(Id::Full, 0, 5 | bit::CR1_OVER8);
        u.write(reg::CR2, bit::CR2_ABREN | mode << 21, !0, Tick(0));
        u.push_timed_rx(0, 19, Tick(1));
        u.sync(Tick(200));
        assert_eq!(
            u.config(reg::ISR).unwrap() & (bit::ISR_ABRE | bit::ISR_ABRF),
            bit::ISR_ABRE | bit::ISR_ABRF
        );
        assert_eq!(u.read(reg::ISR, Tick(200)) & 0x22, 0x22);
        u.read(reg::RDR, Tick(200));
        u.write(reg::ICR, bit::ISR_FE, !0, Tick(200));
        u.write(reg::RQR, bit::RQR_ABRRQ, !0, Tick(200));
        u.push_timed_rx(pattern, 19, Tick(201));
        u.sync(Tick(391));
        assert_eq!(u.config(reg::BRR), Some(0x23));
        assert_eq!(
            u.config(reg::ISR).unwrap() & (bit::ISR_ABRE | bit::ISR_ABRF),
            bit::ISR_ABRF
        );
        assert_eq!(u.read(reg::RDR, Tick(391)), u32::from(pattern));
    }
}

#[test]
fn mute_until_idle_then_match_and_restart_timeout() {
    let mut u = uart(Id::Full, 16, 5 | bit::CR1_MME | bit::CR1_CMIE);
    u.write(reg::RTOR, 6, !0, Tick(0));
    u.write(reg::CR2, 0x42000000 | bit::CR2_RTOEN, !0, Tick(0));
    u.write(reg::RQR, bit::RQR_MMRQ, !0, Tick(0));
    u.push_rx(1, Tick(1));
    u.sync(Tick(321));
    assert_eq!(
        u.config(reg::ISR).unwrap() & (bit::ISR_RXNE | bit::ISR_RWU),
        0
    );
    u.write(reg::ICR, bit::ISR_RTOF, !0, Tick(321));
    u.push_rx(0x42, Tick(322));
    u.push_rx(0x43, Tick(500));
    u.sync(Tick(482));
    assert!(u.irq_line());
    u.read(reg::RDR, Tick(482));
    u.write(reg::ICR, bit::ISR_CMF, !0, Tick(482));
    assert!(!u.irq_line());
    assert_eq!(u.read(reg::ISR, Tick(755)) & bit::ISR_RTOF, 0);
    assert_ne!(u.read(reg::ISR, Tick(756)) & bit::ISR_RTOF, 0);
}

// RM0444 §33.5, Fig. 329 and SPI slave underrun error.
#[test]
fn external_clock_respects_nss_and_reports_underrun() {
    let mut u = uart(Id::Full, 0, 0);
    u.write(reg::CR2, bit::CR2_SLVEN, !0, Tick(0));
    u.write(reg::CR3, bit::CR3_EIE, !0, Tick(0));
    u.write(reg::CR1, 13, !0, Tick(0));
    u.write(reg::TDR, 0xa5, !0, Tick(0));
    assert_eq!(u.slave_edge(Tick(1), true, true, false), None);
    for i in 0..16 {
        assert_eq!(
            u.slave_edge(
                Tick(10 + i * 4),
                false,
                i % 2 == 0,
                0x39 & (1 << (i / 2)) != 0
            ),
            Some(0xa5 & (1 << (i / 2)) != 0)
        );
    }
    assert_eq!(u.read(reg::RDR, Tick(80)), 0x39);
    u.slave_edge(Tick(90), false, true, false);
    assert!(u.irq_line());
    u.write(reg::ICR, bit::ISR_UDR, !0, Tick(91));
    assert!(!u.irq_line());
}

// RM0444 §33.5 smartcard clock and IrDA SIR pulse timing.
#[test]
fn card_clock_and_optical_pulses() {
    use mimop_stm32_common::ip::usart_v2::WireEvent;
    let mut u = uart(Id::Full, 16, 0);
    u.observe_wire();
    for (r, v) in [
        (reg::GTPR, 4),
        (reg::CR3, bit::CR3_SCEN),
        (reg::CR2, bit::CR2_CLKEN),
        (reg::CR1, 9),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    u.sync(Tick(12));
    assert_eq!(
        u.take_wire_events()
            .iter()
            .filter(|e| matches!(e, WireEvent::Ck(..)))
            .count(),
        3
    );
    let mut u = uart(Id::Full, 16, 0);
    u.observe_wire();
    u.write(reg::CR3, bit::CR3_IREN, !0, Tick(0));
    u.write(reg::CR1, 9, !0, Tick(0));
    u.write(reg::TDR, 255, !0, Tick(0));
    u.sync(Tick(320));
    let events = u.take_wire_events();
    assert!(events.contains(&WireEvent::Tx(Tick(160), true)));
    assert!(events.contains(&WireEvent::Tx(Tick(163), false)));
}

// RM0444 §33.5 single-wire half-duplex. An open-drain peer starts one bit late.
#[test]
fn overlapping_slots_follow_their_own_start_edges() {
    let mut u = uart(Id::Full, 16, 13);
    u.observe_wire();
    u.write(reg::CR3, 8, !0, Tick(0));
    u.write(reg::TDR, 0x55, !0, Tick(0));
    u.push_rx(0xff, Tick(176));
    u.sync(Tick(336));
    assert_eq!(u.read(reg::RDR, Tick(336)), 0xaa);
}

// RM0444 §33.5 receiver noise detection. Only the last majority sample crosses the edge.
#[test]
fn onebit_suppresses_disagreement() {
    for (mode, noise) in [(0, bit::ISR_NE), (bit::CR3_ONEBIT, 0)] {
        let mut u = uart(Id::Full, 160, 5);
        u.write(reg::CR3, mode, !0, Tick(0));
        u.push_timed_rx(0, 152, Tick(0));
        u.sync(Tick(1600));
        assert_eq!(u.read(reg::ISR, Tick(1600)) & bit::ISR_NE, noise);
    }
}

// RM0444 §33.5 smartcard clock. Restoring the observer must preserve divider phase.
#[test]
fn smartcard_restore_between_edges() {
    let mut u = uart(Id::Full, 16, 0);
    u.observe_wire();
    for (r, v) in [
        (reg::GTPR, 4),
        (reg::CR3, bit::CR3_SCEN),
        (reg::CR2, bit::CR2_CLKEN),
        (reg::CR1, 9),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    u.sync(Tick(6));
    let mut v: UsartV2<Id> = postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
    u.take_wire_events();
    v.observe_wire();
    u.sync(Tick(17));
    v.sync(Tick(17));
    assert_eq!(u.take_wire_events(), v.take_wire_events());
}

// RM0444 §§33.4, 33.5.20, 34.4.13. Basic USARTs retain both delay fields.
// LPUART counts kernel cycles with P derived from the high bits of BRR.
#[test]
fn de_delays_by_instance() {
    for (id, brr, idle, assertion, release) in [
        (Id::Basic, 16, 160, 24, 19),
        (Id::Lp, 1024, 40, 25, 20),
        (Id::Lp, 4096, 160, 49, 39),
    ] {
        let mut u = uart(id, brr, 9 | 24 << 21 | 19 << 16);
        u.observe_wire();
        u.write(reg::CR3, bit::CR3_DEM, !0, Tick(0));
        u.write(reg::TDR, 65, !0, Tick(0));
        let end = 2 * idle + assertion;
        u.sync(Tick(end + release));
        assert_eq!(u.take_tx()[0].end, Tick(end));
        assert!(
            u.take_wire_events()
                .contains(&WireEvent::De(Tick(end + release), false))
        );
    }
}

// RM0444 §33.8.1. A write during DEDT must wait through both delays.
#[test]
fn de_restart_during_release() {
    let mut u = uart(Id::Full, 16, 9 | 2 << 21 | 3 << 16);
    u.observe_wire();
    u.write(reg::CR3, bit::CR3_DEM, !0, Tick(0));
    u.write(reg::TDR, 65, !0, Tick(0));
    u.write(reg::TDR, 66, !0, Tick(323));
    u.sync(Tick(490));
    assert_eq!(u.take_tx()[1].end, Tick(487));
}

// RM0444 §33.5.6. The outer vote can report noise without changing data.
#[test]
fn pad_vote_and_restore() {
    for one in [false, true] {
        let mut u = uart(Id::Full, 32, 5);
        if one {
            u.write(reg::CR3, bit::CR3_ONEBIT, !0, Tick(0));
        }
        u.rx_pad(false, Tick(0));
        u.rx_pad(true, Tick(32));
        u.rx_pad(false, Tick(45));
        u.rx_pad(true, Tick(47));
        let state = serde_json::to_vec(&u).unwrap();
        let mut restored: UsartV2<Id> = serde_json::from_slice(&state).unwrap();
        for v in [&mut u, &mut restored] {
            v.rx_pad(false, Tick(288));
            let flags = v.read(reg::ISR, Tick(320));
            assert_eq!(flags & bit::ISR_NE != 0, !one);
            assert_ne!(flags & bit::ISR_FE, 0);
            assert_eq!(v.read(reg::RDR, Tick(320)), 255);
        }
    }
}

// RM0444 §33.5.6 and USART_CR2.LBDL.
#[test]
fn pad_rejects_glitch_and_times_break() {
    for length in [10, 11] {
        let mut u = uart(Id::Full, 16, 5);
        u.write(
            reg::CR2,
            bit::CR2_LINEN | bit::CR2_LBDIE | ((length - 10) << 5),
            !0,
            Tick(0),
        );
        u.rx_pad(false, Tick(0));
        u.rx_pad(true, Tick(2));
        assert_eq!(
            u.read(reg::ISR, Tick(200)) & (bit::ISR_RXFNE | bit::ISR_LBDF),
            0
        );
        u.rx_pad(false, Tick(201));
        let end = 201 + 16 * u64::from(length);
        assert_eq!(u.read(reg::ISR, Tick(end - 1)) & bit::ISR_LBDF, 0);
        assert_ne!(u.read(reg::ISR, Tick(end)) & bit::ISR_LBDF, 0);
    }
}

// RM0383 §19.3.3 and RM0008 §27.3.3. RX is sampled independently of TX.
#[test]
fn legacy_pad_rx() {
    use mimop_stm32_common::ip::usart::{Usart, bit, reg};
    let mut u = Usart::new();
    u.write(reg::BRR, 32, !0, Tick(0));
    u.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));
    for slot in 0..10 {
        u.rx_pad((0x34a >> slot) & 1 != 0, Tick(slot * 32));
    }
    assert_eq!(u.read(reg::DR, Tick(320)), 0xa5);
}

// RM0444 §33.5.14. CPHA selects the leading or trailing edge of each pulse.
#[test]
fn master_samples_pad_on_selected_edges() {
    for mode in 0..4 {
        let mut u = uart(Id::Full, 32, 13);
        u.write(
            reg::CR2,
            bit::CR2_CLKEN | bit::CR2_LBCL | mode << 9,
            !0,
            Tick(0),
        );
        u.write(reg::TDR, 0, !0, Tick(0));
        for i in 0..8 {
            let at = Tick(360 + i * 32);
            u.rx_pad(0xa5 & (1 << i) != 0, at);
            u.rx_pad(0x5a & (1 << i) != 0, Tick(at.0 + 16));
        }
        assert_eq!(
            u.read(reg::RDR, Tick(640)),
            if mode & 1 == 0 { 0xa5 } else { 0x5a }
        );
    }
}

// RM0444 §33.5.18. The transceiver inverts TX. Pulses shorter than one
// prescaler period must not start a frame in either receive mode.
#[test]
fn irda_pad_decodes_pulses() {
    for low_power in [false, true] {
        let mut u = uart(Id::Full, 64, 5);
        u.write(reg::GTPR, 3, !0, Tick(0));
        u.write(
            reg::CR3,
            bit::CR3_IREN | if low_power { bit::CR3_IRLP } else { 0 },
            !0,
            Tick(0),
        );
        u.rx_pad(false, Tick(0));
        u.rx_pad(true, Tick(2));
        assert_eq!(u.read(reg::ISR, Tick(700)) & bit::ISR_RXFNE, 0);
        for i in 0..9 {
            if (0x124 >> i) & 1 == 0 {
                let start = 704 + i * 64;
                u.rx_pad(false, Tick(start));
                u.rx_pad(true, Tick(start + if low_power { 9 } else { 12 }));
            }
        }
        assert_eq!(u.read(reg::ISR, Tick(1400)) & 0x2f, 32);
        assert_eq!(u.read(reg::RDR, Tick(1400)), 0x92);
    }
}

// RM0444 §33.5.9. Measure RX transitions independently of the initial BRR.
#[test]
fn pad_auto_baud() {
    for (mode, pattern) in [(0, 0x83), (1, 0xfd), (2, 0x7f), (3, 0x55)] {
        let mut u = uart(Id::Full, 96, 5);
        u.write(reg::CR2, bit::CR2_ABREN | mode << 21, !0, Tick(0));
        for i in 0..10 {
            u.rx_pad(((pattern << 1 | 0x200) >> i) & 1 != 0, Tick(100 + i * 32));
        }
        let flags = u.read(reg::ISR, Tick(420));
        assert_eq!(flags & (bit::ISR_ABRE | bit::ISR_ABRF), bit::ISR_ABRF);
        assert_eq!(u.config(reg::BRR), Some(32));
        assert_eq!(u.read(reg::RDR, Tick(420)), pattern);
    }
}

// RM0444 §33.5.17, figure 331. Stop-bit NACK on TX requests retransmission.
#[test]
fn smartcard_pad_retry() {
    let mut u = UsartV2::new(Id::Full);
    for (r, v) in [
        (reg::BRR, 32),
        (reg::CR2, 3 << 12),
        (reg::CR3, 0x30 | 1 << 17),
        (reg::CR1, bit::CR1_M0 | bit::CR1_PCE | 13),
        (reg::TDR, 0x45),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    u.rx_pad(false, Tick(352));
    u.rx_pad(true, Tick(384));
    u.sync(Tick(1300));
    assert_eq!(
        u.take_tx().iter().map(|f| f.data).collect::<Vec<_>>(),
        [0x45, 0x45]
    );
    assert_eq!(u.read(reg::ISR, Tick(1300)) & bit::ISR_RXFNE, 0);
}

// RM0444 §33.5.17. Reject the bad parity word and signal NACK for one ETU.
#[test]
fn smartcard_pad_nack() {
    let mut u = UsartV2::new(Id::Full);
    for (r, v) in [
        (reg::BRR, 32),
        (reg::CR2, 3 << 12),
        (reg::CR3, 0x30 | 1 << 17),
        (reg::CR1, bit::CR1_M0 | bit::CR1_PCE | 5),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    u.rx_pad(false, Tick(0));
    u.rx_pad(true, Tick(288));
    u.sync(Tick(352));
    assert_eq!(u.tx_pad_at(Tick(352)), Some(false));
    u.sync(Tick(384));
    assert_ne!(u.tx_pad_at(Tick(384)), Some(false));
    assert_eq!(u.read(reg::ISR, Tick(384)) & bit::ISR_RXFNE, 0);
}

// RM0444 §33.5.21 p.1033. Only a validated start bit wakes Stop, at its end.
#[test]
fn pad_start_wakes_at_end_of_start_bit() {
    let mut u = uart(Id::Full, 32, 7);
    u.write(reg::CR3, bit::WUS_START | bit::CR3_WUFIE, !0, Tick(0));
    u.set_stop_mode(true);
    u.rx_pad(false, Tick(0));
    u.rx_pad(true, Tick(2));
    u.sync(Tick(64));
    assert!(!u.wake_irq());
    u.rx_pad(false, Tick(65));
    u.sync(Tick(96));
    assert!(!u.wake_irq());
    u.sync(Tick(97));
    assert!(u.wake_irq());
    assert_ne!(u.read(reg::ISR, Tick(97)) & bit::ISR_BUSY, 0);
}

// RM0444 §§34.4.6–7. Count the BRR fraction from the start edge through
// the third stop vote, including when the first stop bit is ignored.
#[test]
fn lpuart_fractional_pad_deadlines() {
    for brr in [0x380, 0x10f8, 0x1ffff] {
        for stops in [1, 2] {
            let mut u = uart(Id::Lp, brr, 5);
            u.write(reg::CR2, (stops - 1) << 13, !0, Tick(0));
            u.rx_pad(false, Tick(0));
            let bit = |i: u64| Tick(i * u64::from(brr) / 256);
            u.sync(bit(5));
            let mut v: UsartV2<Id> =
                postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
            for rx in [&mut u, &mut v] {
                rx.rx_pad(true, bit(8 + u64::from(stops)));
                let last = (16 * (8 + u64::from(stops)) + 9) * u64::from(brr) / 4096;
                assert_eq!(rx.read(reg::ISR, Tick(last - 1)) & bit::ISR_RXFNE, 0);
                assert_eq!(
                    rx.read(reg::ISR, Tick(last)) & (bit::ISR_RXFNE | bit::ISR_FE),
                    bit::ISR_RXFNE
                );
                assert_eq!(rx.read(reg::RDR, Tick(last)), 0);
            }
        }
    }
}

// RM0444 §33.5.9, RM0351 §40.5.6, RM0433 §48.5.9 and USART_ISR.
// An extra transition pair between votes must not pass as a clean 0x55.
#[test]
fn auto_baud_intermediate_edges_and_rearm() {
    for over in [0, bit::CR1_OVER8] {
        let mut u = uart(Id::Full, 96, 5 | over);
        u.write(reg::CR2, bit::CR2_ABREN | 3 << 21, !0, Tick(0));
        for i in 0..=3 {
            u.rx_pad(i % 2 != 0, Tick(i * 32));
        }
        let mut v: UsartV2<Id> = postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
        for rx in [&mut u, &mut v] {
            rx.rx_pad(false, Tick(100));
            rx.rx_pad(true, Tick(102));
            for i in 4..=9 {
                rx.rx_pad(i % 2 != 0, Tick(i * 32));
            }
            let flags = bit::ISR_ABRF | bit::ISR_ABRE | bit::ISR_FE | bit::ISR_RXFNE;
            assert_eq!(rx.read(reg::ISR, Tick(320)) & flags, flags);
            rx.read(reg::RDR, Tick(320));
            rx.write(reg::ICR, bit::ISR_FE, !0, Tick(320));
            rx.write(reg::RQR, bit::RQR_ABRRQ, !0, Tick(320));
            for i in 0..=9 {
                rx.rx_pad(i % 2 != 0, Tick(330 + i * 32));
            }
            assert_eq!(
                rx.read(reg::ISR, Tick(650)) & flags,
                bit::ISR_ABRF | bit::ISR_RXFNE
            );
            assert_eq!(rx.read(reg::RDR, Tick(650)), 0x55);
        }
    }
}

// RM0444 §33.5.14 and RM0433 §48.5.14. A selected slave consumes
// one FIFO entry on the first clock and repeats the last word on underrun.
#[test]
fn slave_fifo_pad_dma_and_underrun() {
    let mut u = uart(Id::Full, 0, 0);
    for (r, v) in [
        (reg::CR2, bit::CR2_SLVEN | bit::CR2_DIS_NSS),
        (reg::CR3, bit::CR3_DMAT | bit::CR3_EIE),
        (reg::CR1, bit::CR1_FIFOEN | 9),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    for i in 0..8 {
        u.write(reg::TDR, 0x85 + i, !0, Tick(0));
    }
    assert!(!u.tx_dma_request());
    for frame in 0..9 {
        for edge in 0..16 {
            let t = Tick(4 * (frame * 16 + edge + 1));
            let word = 0x85 + frame.min(7);
            assert_eq!(u.tx_pad_at(t), Some(word & (1 << (edge / 2)) != 0));
            u.slave_edge(t, true, edge % 2 == 0, false);
            assert!(u.tx_dma_request());
            assert_eq!(u.irq_line(), frame == 8);
            if frame == 3 && edge == 6 {
                u = postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
            }
        }
    }
    assert_ne!(u.read(reg::ISR, Tick(580)) & bit::ISR_TC, 0);
}

// RM0008 §27, RM0383 §19, RM0444 §§33.5.15 and 34.4.
// A peer only pulls down bit 2. The local start must arm the sampler
// even when there is no trace and the peer never drives a start bit.
#[test]
fn shared_pad_local_start_and_remote_low() {
    for (id, brr) in [(Id::Full, 32), (Id::Basic, 32), (Id::Lp, 8192)] {
        let mut u = uart(id, brr, 0);
        u.write(reg::CR3, 8, !0, Tick(0));
        u.write(reg::CR1, 13, !0, Tick(0));
        u.write(reg::TDR, 0xf5, !0, Tick(0));
        u.rx_pad(false, Tick(420));
        let mut v: UsartV2<Id> = postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
        for rx in [&mut u, &mut v] {
            rx.rx_pad(true, Tick(440));
            assert_eq!(rx.read(reg::ISR, Tick(640)) & 0x2f, 32);
            assert_eq!(rx.read(reg::RDR, Tick(640)), 0xf1);
            assert_eq!(rx.read(reg::ISR, Tick(800)) & 0x2f, 0);
        }
    }
    use mimop_stm32_common::ip::usart::{Usart, reg as legacy};
    let mut u = Usart::new();
    for (r, v) in [
        (legacy::BRR, 32),
        (legacy::CR3, 8),
        (legacy::CR1, 0x200c),
        (legacy::DR, 0xf5),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    u.rx_pad(false, Tick(420));
    u.rx_pad(true, Tick(440));
    assert_eq!(u.read(legacy::SR, Tick(640)) & 0x2f, 32);
    assert_eq!(u.read(legacy::DR, Tick(640)), 0xf1);
    assert_eq!(u.read(legacy::SR, Tick(800)) & 0x2f, 0);
}

// RM0444 §33.8 USART_CR2.CLKEN and USART_GTPR.PSC, RM0008 §27.6.7.
// CK runs during reception even without a TX frame or trace subscriber.
#[test]
fn card_clock_without_trace() {
    let mut u = uart(Id::Full, 32, 0);
    for (r, v) in [
        (reg::CR3, 32),
        (reg::GTPR, 0x23),
        (reg::CR2, 0x3800),
        (reg::CR1, 5),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    use mimop_stm32_common::ip::usart::{Usart, reg as legacy};
    let mut old = Usart::new();
    for (r, v) in [
        (legacy::CR3, 32),
        (legacy::GTPR, 0x23),
        (legacy::CR2, 0x3800),
        (legacy::CR1, 0x2004),
    ] {
        old.write(r, v, !0, Tick(0));
    }
    for (t, level) in [(2, false), (3, true), (6, false), (15, true)] {
        u.sync(Tick(t));
        old.sync(Tick(t));
        assert_eq!(u.clock_level(), Some(level));
        assert_eq!(old.clock_level(), Some(level));
    }
}

// RM0444 §§33.5.16–17, RM0351 §40.5 and RM0433 §48.5.
// A smartcard has no TE idle frame. The parity slot follows the eight
// payload bits even with the inverse convention.
#[test]
fn card_inverse_guard_and_block_timeout() {
    let mut u = uart(Id::Full, 32, 0);
    for (r, v) in [
        (reg::GTPR, 3 << 8),
        (reg::RTOR, 5),
        (
            reg::CR2,
            0x3000 | bit::CR2_MSBFIRST | 1 << 18 | bit::CR2_RTOEN,
        ),
        (reg::CR3, 32),
        (reg::CR1, 0x140d),
        (reg::TDR, 1),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    assert_eq!(u.encode_word(1), 0x7f);
    u.sync(Tick(15));
    assert_eq!(u.tx_pad_at(Tick(15)), Some(true));
    u.sync(Tick(16));
    assert_eq!(u.tx_pad_at(Tick(16)), Some(false));
    let mut v: UsartV2<Id> = postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
    for rx in [&mut u, &mut v] {
        assert_eq!(
            rx.read(reg::ISR, Tick(384)) & (bit::ISR_TCBGT | bit::ISR_TC),
            bit::ISR_TCBGT
        );
        assert_eq!(rx.read(reg::ISR, Tick(479)) & bit::ISR_TC, 0);
        assert_ne!(rx.read(reg::ISR, Tick(480)) & bit::ISR_TC, 0);
        assert_eq!(rx.read(reg::ISR, Tick(543)) & bit::ISR_RTOF, 0);
        assert_ne!(rx.read(reg::ISR, Tick(544)) & bit::ISR_RTOF, 0);
        for i in 0..4 {
            rx.inject_rx(0x7f, Tick(550 + i));
            assert_eq!(rx.read(reg::RDR, Tick(550 + i)), 0x101);
            assert_eq!(
                rx.read(reg::ISR, Tick(550 + i)) & bit::ISR_EOBF != 0,
                i == 3
            );
        }
    }
}

// RM0444 §33.5.6 and §33.5.16. STOP=01 skips the stop vote.
// Timeouts start at the beginning of a half stop or the end of a long stop.
#[test]
fn card_stop_and_character_timeout() {
    for (stop, origin) in [(1, 320), (3, 368)] {
        let mut u = uart(Id::Full, 32, 0);
        for (r, v) in [
            (reg::RTOR, 4),
            (reg::CR2, stop << 12 | bit::CR2_RTOEN),
            (reg::CR3, 32),
            (reg::CR1, 0x1405),
        ] {
            u.write(r, v, !0, Tick(0));
        }
        u.rx_pad(false, Tick(0));
        assert_eq!(
            u.read(reg::ISR, Tick(370)) & 0x22,
            if stop == 1 { 32 } else { 34 }
        );
        assert_eq!(u.read(reg::ISR, Tick(origin + 127)) & bit::ISR_RTOF, 0);
        assert_ne!(u.read(reg::ISR, Tick(origin + 128)) & bit::ISR_RTOF, 0);
    }
}

// RM0444 §33.5.17, figure 331. The three NACK samples straddle the
// stop decision. Exhausting SCARCNT leaves the next byte in TDR.
#[test]
fn smartcard_nack_vote_and_exhaustion() {
    for (lo, hi, rejected) in [(367, 369, false), (365, 372, true)] {
        let mut u = uart(Id::Full, 32, 0);
        for (r, v) in [
            (reg::GTPR, 5 << 8),
            (reg::CR2, 0x3000),
            (reg::CR3, 0x30),
            (reg::CR1, 0x140d),
            (reg::TDR, 1),
        ] {
            u.write(r, v, !0, Tick(0));
        }
        u.write(reg::TDR, 2, !0, Tick(64));
        u.rx_pad(false, Tick(lo));
        u.rx_pad(true, Tick(hi));
        let flags = u.read(reg::ISR, Tick(384));
        assert_eq!(
            flags & (bit::ISR_TC | bit::ISR_FE),
            if rejected { 66 } else { 0 }
        );
        u.sync(Tick(1100));
        assert_eq!(u.take_tx().len(), if rejected { 1 } else { 2 });
    }
}

// RM0444 §33.5.17. Firmware replaces BWT with CWT after reading the first
// byte and can update BLEN after the first end-of-block interrupt.
#[test]
fn smartcard_reprogram_wait_and_length() {
    let mut u = uart(Id::Full, 32, 0);
    for (r, v) in [
        (reg::RTOR, 40),
        (reg::CR2, 0x3000 | bit::CR2_RTOEN),
        (reg::CR3, 32),
        (reg::CR1, 0x1405),
    ] {
        u.write(r, v, !0, Tick(0));
    }
    u.inject_rx(0, Tick(100));
    u.read(reg::RDR, Tick(101));
    u.write(reg::RTOR, 3, !0, Tick(120));
    assert_eq!(u.read(reg::ISR, Tick(195)) & bit::ISR_RTOF, 0);
    assert_ne!(u.read(reg::ISR, Tick(196)) & bit::ISR_RTOF, 0);
    for i in 2..=6 {
        if i == 5 {
            u.write(reg::ICR, bit::ISR_EOBF, !0, Tick(205));
            u.write(reg::RTOR, 2 << 24 | 3, !0, Tick(205));
        }
        u.inject_rx(0, Tick(200 + i));
        u.read(reg::RDR, Tick(200 + i));
        assert_eq!(
            u.read(reg::ISR, Tick(200 + i)) & bit::ISR_EOBF != 0,
            i == 4 || i == 6
        );
    }
}
