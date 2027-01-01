use mimop::{components::audio::AudioSample, state::RestoreState, time::Tick};
use mimop_stm32_common::ip::spi_v3::{SpiV3, SpiV3Capabilities as Caps, bit::*, reg::*};

fn setup(cfg: u32) -> SpiV3 {
    let mut s = SpiV3::new(Caps::FULL);
    s.write(CFG1, CFG1_TXDMAEN | CFG1_RXDMAEN | 7, !0, Tick(0));
    s.write(I2SCFGR, 1 | cfg, !0, Tick(0));
    assert_eq!(s.unsupported(), None);
    s
}

// RM0433 §§50.9.7–11 and 50.9.15. The first word starts after the startup clocks.
#[test]
fn stereo_pcm_dma_irq_and_restore() {
    for standard in [0, 16, 32, 48, 48 | I2SCFGR_PCMSYNC] {
        for (len, slot, width) in [(0, 16, 16), (0, 32, 16), (1, 32, 24), (2, 32, 32)] {
            let cfg = 10 | standard | (len << 8) | if slot == 32 { I2SCFGR_CHLEN } else { 0 };
            let mut s = setup(cfg | (2 << 16));
            s.write(CR1, CR1_SPE, !0, Tick(0));
            assert!(s.tx_dma_request());
            s.write(IER, IER_RXPIE, !0, Tick(0));
            let pcm = standard & 48 == 48;
            s.audio_port()
                .enqueue(AudioSample {
                    tick: Tick(0),
                    channel: 0,
                    value: -2,
                })
                .unwrap();
            if width == 16 {
                s.write(TXDR, 0x0003ffff, !0, Tick(0));
            } else {
                s.write(TXDR, !0, !0, Tick(0));
                s.write(TXDR, 3, !0, Tick(0));
            }
            s.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(0));
            let mut count = 0;
            while !s.irq_line() && count < 100 {
                s.sync_audio(s.next_event().unwrap(), false);
                count += 1;
                if count == 17 {
                    let bytes = serde_json::to_vec(&s).unwrap();
                    s = serde_json::from_slice(&bytes).unwrap();
                    s.validate_restored().unwrap();
                }
            }
            assert!(s.rx_dma_request());
            let left = s.audio_port().take().unwrap();
            assert_eq!((left.channel, left.value), (0, -1));
            let mask = u32::MAX >> (32 - width);
            assert_eq!(s.read(RXDR, left.tick) & mask, mask - 1);
            assert!(!s.irq_line());
            for _ in 0..slot * 2 {
                s.sync_audio(s.next_event().unwrap(), false);
            }
            let next = s.audio_port().take().unwrap();
            assert_eq!((next.channel, next.value), (u8::from(!pcm), 3));
            assert_eq!(next.tick.0 - left.tick.0, slot * 4);
        }
    }
}

// RM0433 §50.9.9. MCK runs independently of SPE. Divisor 5 is legal.
#[test]
fn master_clock_without_spe_and_idle_slave() {
    let mut s = setup(4 | I2SCFGR_MCKOE | I2SCFGR_ODD | (2 << 16));
    s.sync_audio(Tick(50), false);
    assert!(!s.audio_pins().mck);
    assert!(s.next_event().unwrap().0 > 50);
    s.sync_audio(Tick(53), false);
    assert!(s.audio_pins().mck);
    s.write(I2SCFGR, 1 | I2SCFGR_FIXCH, !0, Tick(53));
    s.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(53));
    assert_eq!(s.next_event(), None);
}

// RM0433 §§50.9.4–8. WS is sampled with data. Philips/PCM precede the MSB.
#[test]
fn master_to_slave_wire_loopback_and_suspension() {
    for standard in [0, 16, 32, 48, 48 | I2SCFGR_PCMSYNC] {
        let mut master = setup(4 | standard | (2 << 16));
        let mut slave = setup(2 | standard | I2SCFGR_FIXCH);
        slave.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(0));
        master.write(CR1, CR1_SPE, !0, Tick(0));
        master.write(TXDR, 0x63cd852a, !0, Tick(0));
        master.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(0));
        for i in 0..100 {
            let Some(t) = master.next_event() else { break };
            master.sync_audio(t, false);
            let p = master.audio_pins();
            slave.audio_edge(t, p.ck, p.ws, p.sd);
            if i == 20 {
                master.write(CR1, CR1_SPE | CR1_CSUSP, !0, t);
            }
        }
        assert_ne!(master.peek(SR).unwrap() & SR_SUSP, 0);
        assert!(slave.rx_dma_request());
        assert_eq!(
            slave.read(RXDR, Tick(500)),
            if standard & 48 == 48 {
                0x852a
            } else {
                0x63cd852a
            }
        );
    }
}

// RM0433 §50.9.9. No I2S clock edges elapse while the kernel is stopped.
#[test]
fn gated_prescaler_resumes_in_place() {
    let mut s = setup(4 | I2SCFGR_MCKOE | (4 << 16));
    assert_eq!(s.next_event(), Some(Tick(4)));
    s.skip_gated_interval(9);
    assert_eq!(s.next_event(), Some(Tick(13)));
    s.set_clock_enabled(false, Tick(12));
    assert_eq!(s.next_event(), None);
    s.validate_restored().unwrap();
    s.sync_audio(Tick(80), false);
    assert!(!s.audio_pins().mck);
    s.set_clock_enabled(true, Tick(90));
    assert_eq!(s.next_event(), Some(Tick(91)));
}

fn sample(s: &mut SpiV3, ws: bool, sd: bool, t: u64) {
    s.audio_edge(Tick(t * 2), false, ws, sd);
    s.audio_edge(Tick(t * 2 + 1), true, ws, sd);
}

// RM0433 §§50.9.7, 50.9.14 Figs. 644–645. WS starts each new MSB-aligned slot.
#[test]
fn variable_slot_and_resync() {
    for (len, fixed, error) in [
        (40, false, false),
        (16, true, false),
        (20, true, true),
        (9, false, true),
        (9, true, true),
    ] {
        let mut s = setup(2 | 16 | if fixed { I2SCFGR_FIXCH } else { 0 });
        s.write(IER, IER_TIFREIE, !0, Tick(0));
        s.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(0));
        sample(&mut s, false, false, 0);
        for n in 0..len {
            sample(&mut s, true, n < 16 && 0x8451 & (0x8000 >> n) != 0, n + 1);
            if n == 7 {
                s = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
                s.validate_restored().unwrap();
            }
        }
        for n in 0..16 {
            sample(&mut s, false, 0x573e & (0x8000 >> n) != 0, len + n + 1);
        }
        assert_eq!(s.irq_line(), error, "length {len}, fixed {fixed}");
        assert_eq!(
            s.read(RXDR, Tick(150)),
            if len < 16 { 0x573e } else { 0x573e8451 }
        );
        assert!(!s.rx_dma_request());
        s.write(IFCR, IFCR_TIFREC, !0, Tick(150));
        assert!(!s.irq_line());
    }
}

// RM0433 §50.9 data ordering. Reverse only the payload, leaving slot padding in place.
#[test]
fn lsb_first_audio() {
    for standard in [0, 16, 32, 48, 48 | I2SCFGR_PCMSYNC] {
        let mut m = setup(4 | standard | I2SCFGR_CHLEN | (2 << 16));
        let mut s = setup(2 | standard | I2SCFGR_CHLEN | I2SCFGR_FIXCH);
        for ctl in [&mut m, &mut s] {
            ctl.write(CFG2, CFG2_LSBFRST, !0, Tick(0));
            ctl.write(CR1, CR1_SPE, !0, Tick(0));
        }
        m.write(TXDR, 0x13570001, !0, Tick(0));
        for ctl in [&mut m, &mut s] {
            ctl.write(CR1, CR1_CSTART | CR1_SPE, !0, Tick(0));
        }
        let mut high = Vec::new();
        while !s.rx_dma_request() {
            let t = m.next_event().unwrap();
            assert!(t.0 <= 160);
            m.sync_audio(t, false);
            let pins = m.audio_pins();
            if pins.ck && pins.sd {
                high.push(t.0);
            }
            s.audio_edge(t, pins.ck, pins.ws, pins.sd);
        }
        assert_eq!(
            high,
            [match standard {
                16 => 18,
                32 => 82,
                _ => 22,
            }]
        );
        assert_eq!(s.read(RXDR, Tick(160)), 1);
    }
}

// RM0433 §§50.9.14, 50.11. I2SCFGR.FIXCH=0 ignores CHLEN even beyond bit 16.
#[test]
fn variable_wide_philips() {
    for bits in [24, 32] {
        let mut s = setup(2 | if bits == 24 { 1 << 8 } else { 2 << 8 });
        s.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(0));
        sample(&mut s, true, false, 0);
        sample(&mut s, false, false, 1);
        for i in 0..48 {
            sample(&mut s, i == 47, i == 0 || i == bits - 1, i + 2);
            if i == 18 || i == 45 {
                s = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
                s.validate_restored().unwrap();
            }
        }
        assert_eq!(s.read(RXDR, Tick(110)), 1 | (1 << (bits - 1)));
        assert_eq!(s.peek(SR).unwrap() & (SR_TIFRE | SR_RXP), 0);
    }
}

// RM0433 §50.9.10 and Fig. 641. DATFMT shifts the APB word without changing FIFO occupancy.
#[test]
fn five_24_bit_samples_in_both_alignments() {
    for (align, shift) in [(0, 0), (I2SCFGR_DATFMT, 8)] {
        let mut s = setup(10 | (1 << 8) | I2SCFGR_CHLEN | (2 << 16) | align);
        s.write(CR1, CR1_SPE, !0, Tick(0));
        for i in 0..5 {
            assert!(s.tx_dma_request_for(4));
            s.write(TXDR, (0xfffff0 + i) << shift, !0, Tick(0));
            s.audio_port()
                .enqueue(AudioSample {
                    tick: Tick(0),
                    channel: (i % 2) as u8,
                    value: i as i32 - 5,
                })
                .unwrap();
        }
        assert!(!s.tx_dma_request());
        s.write(CR1, CR1_SPE | CR1_CSTART, !0, Tick(0));
        for i in 0..5 {
            let sample = (0..100)
                .find_map(|_| {
                    s.sync_audio(s.next_event().unwrap(), false);
                    s.audio_port().take()
                })
                .unwrap();
            assert_eq!(sample.value, i - 16);
        }
        assert_eq!(s.peek(SR).unwrap() & (SR_UDR | SR_OVR), 0);
        for i in 0..5 {
            assert_eq!(s.read(RXDR, Tick(1000)), (0xfffffb + i) << shift);
        }
        assert!(!s.rx_dma_request());
    }
}

// RM0433 §§50.9.10 and 50.11.3. DATLEN determines the size of a packet.
#[test]
fn audio_fifo_packet_limit() {
    for (len, max) in [(0, 4), (1, 2), (2, 2)] {
        for frames in [max, max + 1] {
            let mut s = setup(10 | (len << 8) | I2SCFGR_CHLEN | (2 << 16));
            s.write(CFG1, ((frames - 1) << 5) | 7, !0, Tick(0));
            assert_eq!(s.unsupported().is_none(), frames == max);
        }
    }
}
