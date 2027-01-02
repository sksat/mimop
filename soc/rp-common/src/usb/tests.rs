use super::*;
use WriteKind::Normal;
use mimop::components::usb_host::*;
use mimop::state::*;
use proptest::prelude::*;
fn device(v: Variant) -> Controller {
    let mut d = Controller::new(v);
    d.set_link(true, true, false);
    for (r, x) in [(0x40, 1), (0x74, 1), (0x4c, 0x20010000)] {
        d.write(r, x, Normal).unwrap();
    }
    assert!(d.pull_up());
    d
}
fn input(ep: u8) -> Token {
    Token {
        address: 0,
        ep,
        kind: Kind::In,
    }
}
fn out(ep: u8, pid: Pid, b: &[u8]) -> Token {
    Token {
        kind: Kind::Out(pid, Packet::new(b).unwrap()),
        ..input(ep)
    }
}
fn setup() -> Token {
    Token {
        kind: Kind::Setup(Pid::Data0, [1; 8]),
        ..input(0)
    }
}
fn word(d: &mut Controller, n: usize, x: u32) {
    d.dpram_mut()[n..n + 4].copy_from_slice(&x.to_le_bytes());
}

// RP2040 §4.1.2.8.4 / RP2350 §12.7.3.8.4 and USB register tables
#[test]
fn link_reset_and_interrupts() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        let mut d = Controller::new(v);
        let newer = v == Variant::Rp2350;
        assert_eq!(d.read(0x88, 0), if newer { 248 } else { 0 });
        d.set_link(true, true, false);
        d.write(0x74, 1, Normal).unwrap();
        d.write(0x4c, 1 << 16, Normal).unwrap();
        d.write(0x40, 1, WriteKind::Set).unwrap();
        assert_eq!(d.pull_up(), !newer);
        d.write(0x40, 1, Normal).unwrap();
        assert!(d.pull_up());
        d.set_link(true, false, true);
        assert!(!d.pull_up());
        d.set_link(true, true, false);
        d.write(0x78, 12, Normal).unwrap();
        assert_eq!(d.read(0x50, 0) & 1, 1);
        d.write(0, 9, Normal).unwrap();
        assert_eq!(d.token(0, input(0)), Answer::Silent);
        d.bus_reset(1);
        assert_eq!(d.read(0, 1), 0);
        assert!(!d.irq());
        d.write(0x90, 4096, Normal).unwrap();
        assert!(d.irq());
        d.write(0x50, 1 << 19, Normal).unwrap();
        assert!(!d.irq());
        d.write(0x94, 4, Normal).unwrap();
        assert_eq!(d.read(0x98, 1), 4);
        d.suspend(2);
        assert_ne!(d.read(0x50, 2) & 16, 0);
        d.resume(3);
        assert_ne!(d.read(0x8c, 3) & 32768, 0);
        d.sof(5, 42);
        assert_ne!(d.read(0x8c, 5) & (1 << 17), 0);
        assert_eq!(d.read(0x48, 5), 42);
        assert_eq!(d.read(0x8c, 5) & (1 << 17), 0);
        assert_eq!(d.read(0x104, 5), if newer { 20 } else { 0 });
        d.dpram_mut()[42] = 9;
        d.reset();
        assert_eq!(d.dpram()[42], 9);
        assert!(!d.pull_up());
        d.write(0x40, 3, Normal).unwrap();
    }
}
// §4.1.2.8.1–2 / §12.7.3.8.1–2
#[test]
fn setup_preempts_stall_and_preserves_prior_completion() {
    let mut d = device(Variant::Rp2040);
    word(&mut d, 128, 0x8400);
    assert!(matches!(d.token(0, input(0)), Answer::Data(..)));
    d.handshake(1, true);
    word(&mut d, 128, 0x800);
    d.write(0x68, 1, Normal).unwrap();
    assert_eq!(d.token(2, input(0)), Answer::Stall);
    assert_eq!(d.token(3, setup()), Answer::Ack);
    d.handshake(4, true);
    assert_eq!(d.read(0x68, 4), 0);
    assert_eq!(&d.dpram()[..8], &[1; 8]);
    assert_eq!(d.read(0x8c, 4) & 0x10010, 0x10010);
    assert_eq!(d.token(5, input(0)), Answer::Nak);
    word(&mut d, 128, 0xa400);
    d.token(6, input(0));
    d.token(7, setup());
    d.handshake(8, true);
    assert_eq!(d.dpram()[129], 0xa4);
}
// §4.1.2.7–8 / §12.7.3.7–8
#[test]
fn double_completion_reset_select_and_abort() {
    let mut d = device(Variant::Rp2350);
    word(&mut d, 8, 0xe8000180);
    word(&mut d, 136, 0xe4008400);
    for pid in [Pid::Data0, Pid::Data1] {
        assert_eq!(d.token(0, input(1)), Answer::Data(pid, Packet::default()));
        d.handshake(1, true);
    }
    assert_eq!(d.read(0x5c, 2), 0);
    d.write(0x58, 4, Normal).unwrap();
    assert_eq!(d.read(0x58, 2), 4);
    assert_eq!(d.read(0x5c, 2), 4);
    d.write(0x58, 4, Normal).unwrap();
    assert_eq!(d.read(0x58, 2), 0);
    assert_ne!(d.read(0x50, 2) & (1 << 18), 0);
    for _ in 0..2 {
        word(&mut d, 136, 0x9400);
        assert!(matches!(d.token(3, input(1)), Answer::Data(Pid::Data0, _)));
        d.handshake(4, true);
    }
    d.write(0x60, 4, Normal).unwrap();
    assert_eq!(d.read(0x64, 5), 4);
    word(&mut d, 136, 0x9400);
    assert_eq!(d.token(6, input(1)), Answer::Nak);
    d.write(0x64, 4, Normal).unwrap();
    assert_eq!(d.read(0x64, 7), 0);
}
// §4.1.2.8.3 / §12.7.3.8.3
#[test]
fn out_sequence_and_short() {
    let mut d = device(Variant::Rp2350);
    word(&mut d, 132, 0x2440);
    d.token(1, out(0, Pid::Data0, b"x"));
    assert_ne!(d.read(0x50, 1) >> 31, 0);
    assert_eq!(d.dpram()[133], 0x24);
    assert_eq!(d.token(2, out(0, Pid::Data1, b"x")), Answer::Ack);
    d.handshake(3, true);
    assert_eq!(d.dpram()[256], b'x');
    assert_eq!(&d.dpram()[132..134], &[1, 0xa0]);
    assert_ne!(d.read(0x50, 3) & 4096, 0);
}
fn restore<T: serde::Serialize + serde::de::DeserializeOwned>(s: &T) -> T {
    let b = encode_state(
        StateMeta {
            id: "usb",
            variant: &[],
            schema_version: 1,
            firmware_fingerprint: None,
        },
        s,
    )
    .unwrap();
    decode_state(&b, "usb", 1).unwrap().1
}
// §4.1.2.8.2 / §12.7.3.8.2. The CPU must never see an unacknowledged completion.
proptest! {
    #[test]
    fn retry_ownership(
        pid in any::<bool>(),
        len in 0u32..65,
        acks in prop::collection::vec(any::<bool>(), 1..20)
    ) {
        let mut d = device(Variant::Rp2040);
        word(&mut d, 128, 0x8400 | len | ((pid as u32) << 13));
        let expected = if pid { Pid::Data1 } else { Pid::Data0 };
        let payload = Packet::new(&[0; 64][..len as usize]).unwrap();
        for (i, ack) in acks.into_iter().enumerate() {
            let at = 1000 * i as u64;
            prop_assert_eq!(d.token(at, input(0)), Answer::Data(expected, payload));
            let mut copy = restore(&d);
            copy.validate_restored().unwrap();
            copy.handshake(at + 605, ack);
            d.handshake(at + 605, ack);
            prop_assert_eq!(&d, &copy);
            prop_assert_eq!(d.dpram()[129] & 4 == 0, ack);
            prop_assert_eq!(d.read(0x58, at + 605) != 0, ack);
            if ack { break }
            prop_assert_ne!(d.read(0x50, at + 605) & (1 << 27), 0);
        }
    }
}

// Firmware services §4.1.2.8 / §12.7.3.8 events only through MMIO and DPRAM.
#[test]
fn cdc_echo() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        let mut d = device(v);
        let mut h = Host::default();
        let config = [
            9, 2, 41, 0, 2, 1, 0, 128, 50, 9, 4, 0, 0, 0, 2, 2, 1, 0, 9, 4, 1, 0, 2, 10, 0, 0, 0,
            7, 5, 1, 2, 64, 0, 0, 7, 5, 130, 2, 64, 0, 0,
        ];
        let data: Vec<u8> = (0..128).collect();
        let mut request = 0;
        let mut armed = false;
        d.write(0x90, 0x10010, Normal).unwrap();
        for _ in 0..220 {
            let now = h.next_due(&d, 0).unwrap();
            let (mut saved_host, mut saved_device) = restore(&(h.clone(), d.clone()));
            saved_host.validate_restored().unwrap();
            saved_device.validate_restored().unwrap();
            assert_eq!(saved_host.next_due(&saved_device, 0), Some(now));
            saved_host.step(&mut saved_device, now);
            h.step(&mut d, now);
            assert_eq!(saved_host, h);
            assert_eq!(saved_device, d);
            let done = d.read(0x58, now);
            d.write(0x58, done, Normal).unwrap();
            if done & 1 != 0 && request == 5 {
                d.write(0, 1, Normal).unwrap();
            }
            if done & 2 != 0 && request == 32 {
                assert_eq!(&d.dpram()[256..263], &[0, 194, 1, 0, 0, 0, 8]);
                word(&mut d, 128, 0xa400);
            }
            if d.read(0x50, now) & (1 << 17) != 0 {
                assert!(d.irq());
                d.write(0x50, 1 << 17, Normal).unwrap();
                request = d.dpram()[1];
                match request {
                    6 => {
                        let desc: &[u8] = if d.dpram()[3] == 1 {
                            &[18, 1, 0, 2, 0, 0, 0, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]
                        } else {
                            &config
                        };
                        let n = desc.len().min(d.dpram()[6] as usize);
                        d.dpram_mut()[256..256 + n].copy_from_slice(&desc[..n]);
                        word(&mut d, 128, 0xa400 | n as u32);
                        word(&mut d, 132, 0x2400);
                    }
                    32 => word(&mut d, 132, 0x2407),
                    5 | 9 | 34 => word(&mut d, 128, 0xa400),
                    _ => panic!(),
                }
            }
            if h.status() == Status::Ready && !armed {
                armed = true;
                word(&mut d, 12, 0xe8010180);
                word(&mut d, 16, 0xe8010200);
            }
            if armed && d.read(0x70, now) & 16 != 0 && d.dpram()[140] == 0 {
                assert!(!d.irq());
                assert_ne!(d.read(0x8c, now) & (1 << 19), 0);
                d.write(0x70, 16, Normal).unwrap();
                word(&mut d, 140, 0x24400440);
                h.send(&data);
            }
            if done & 8 != 0 && d.dpram()[143] & 128 != 0 {
                d.dpram_mut().copy_within(384..512, 512);
                word(&mut d, 144, 0xa4408440);
            }
        }
        assert_eq!(h.receive().collect::<Vec<_>>(), data);
    }
}

// §4.1.2.7.3 / §12.7.3.7.3. INTE only gates propagation to the CPU.
#[test]
fn nak_observability() {
    let mut d = device(Variant::Rp2040);
    word(&mut d, 8, 0x88010180);
    for mask in [0, 1 << 19] {
        d.write(0x90, mask, Normal).unwrap();
        assert!(!d.can_skip_nak(input(1)));
        assert_eq!(d.token(0, input(1)), Answer::Nak);
        assert_eq!(d.irq(), mask != 0);
        assert!(d.can_skip_nak(input(1)));
        d.write(0x70, 4, Normal).unwrap();
        assert!(!d.can_skip_nak(input(1)));
    }
    d.queued = 4;
    assert!(d.validate_restored().is_err());
}
// §4.1.2.8.3 / §12.7.2.2.3. SIE_CTRL.EP0_STOP_ON_SHORT_PACKET keeps the selector of EP0 after a
// short OUT. Without it, and on the other endpoints, the next packet goes to the other buffer.
#[test]
fn short_double_out() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        for (ep, stop) in [(0, false), (0, true), (1, false), (1, true)] {
            let mut d = device(v);
            // Double buffered EP0 with an interrupt for two buffers, and the pull-up.
            let sie = 0x5001_0000 | u32::from(stop) << 19;
            d.write(0x4c, sie, Normal).unwrap();
            word(&mut d, 12, 0xd8000180);
            word(&mut d, 132 + 8 * usize::from(ep), 0x24400440);
            assert_eq!(d.token(0, out(ep, Pid::Data0, &[])), Answer::Ack);
            d.handshake(1, true);
            assert_eq!(d.read(0x58, 1), 0);
            let a = d.token(2, out(ep, Pid::Data1, &[1; 64]));
            d.handshake(3, true);
            let bit = 2 << (2 * ep);
            if v == Variant::Rp2350 && ep == 0 && stop {
                assert_eq!(a, Answer::Nak);
                assert_eq!(d.read(0x58, 3), 0);
            } else {
                assert_eq!(a, Answer::Ack);
                assert_eq!(d.read(0x58, 3), bit);
                let base = if ep == 0 { 0x140 } else { 0x1c0 };
                assert_eq!(d.dpram()[base], 1);
            }
        }
    }
}

// RP2040 §4.1.2.8.2, RP2350 §12.7.2.2.4 and §12.7.3.8.2
#[test]
fn abort_in_flight_and_error_counters() {
    let mut d = device(Variant::Rp2350);
    word(&mut d, 8, 0xa8020180);
    word(&mut d, 136, 0x8400);
    for n in 0..4 {
        d.token(n * 100, input(1));
        d.handshake(n * 100 + 93, false);
    }
    assert_eq!(d.read(0x10c, 400), 12);
    assert_ne!(d.read(0x8c, 400) & (1 << 21), 0);
    d.write(0x10c, 4, Normal).unwrap();
    assert_eq!(d.read(0x10c, 400), 0);
    d.token(400, input(1));
    d.write(0x60, 4, Normal).unwrap();
    d.handshake(493, true);
    assert_eq!(d.read(0x58, 493), 0);
    assert_eq!(d.dpram()[137], 0x84);
    d.write(0x60, 4, WriteKind::Clr).unwrap();
    word(&mut d, 136, 0x800);
    assert_eq!(d.token(500, input(1)), Answer::Stall);
    assert_eq!(d.read(0x70, 500), 4);
}

// RP2350 §12.7, tables 1332–1337. Only RP2350 has a device watchdog.
#[test]
fn watchdog_expires_before_handshake() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        let mut d = device(v);
        d.write(0x114, 0xc0009, Normal).unwrap();
        word(&mut d, 128, 0x8400);
        d.token(4, input(0));
        if v == Variant::Rp2350 {
            assert_eq!(d.next_due(), Some(7));
            assert_ne!(d.read(0x108, 6), 0);
            d.advance(7);
            assert_eq!(d.read(0x108, 7), 0);
            assert_ne!(d.read(0x8c, 7) & (1 << 22), 0);
            d.write(0x114, 1 << 20, Normal).unwrap();
            assert_eq!(d.read(0x114, 7), 0);
        } else {
            assert_eq!(d.next_due(), None);
        }
        d.handshake(97, true);
        assert_eq!(d.read(0x58, 97), u32::from(v == Variant::Rp2040));
    }
}

// §4.1.2.7.4 / §12.7.3.7.4 and OUT status in §4.1.2.8.3 / §12.7.3.8.3.
proptest! {
    #[test]
    fn double_out_ownership(
        newer in any::<bool>(),
        attempts in prop::collection::vec((any::<bool>(), any::<u8>()), 1..40)
    ) {
        let mut d = device(if newer { Variant::Rp2350 } else { Variant::Rp2040 });
        word(&mut d, 12, 0xe8000180);
        word(&mut d, 140, 0x24010401);
        let mut second = false;
        for (i, (one, byte)) in attempts.into_iter().enumerate() {
            let at = 200 * i as u64;
            let pid = if one { Pid::Data1 } else { Pid::Data0 };
            let before = *d.dpram();
            prop_assert_eq!(d.token(at, out(1, pid, &[byte])), Answer::Ack);
            d.handshake(at + 101, true);
            if one != second {
                prop_assert_eq!(&before, d.dpram());
                prop_assert_eq!(d.read(0x58, at + 101), 0);
                continue;
            }
            let mut expected = before;
            let half = 141 + 2 * usize::from(second);
            expected[half] ^= 0x84;
            expected[384 + 64 * usize::from(second)] = byte;
            prop_assert_eq!(d.dpram(), &expected);
            prop_assert_eq!(d.read(0x58, at + 101), 8);
            prop_assert_eq!(d.read(0x5c, at + 101), 8 * u32::from(second));
            d.write(0x58, 8, Normal).unwrap();
            d.dpram_mut()[half] = before[half];
            second = !second;
        }
    }
}

// RP2040 B.5.1. A token for the aborted direction wedges unrelated endpoints.
#[test]
fn e2_abort_latch() {
    for on in [false, true] {
        let mut d = device(Variant::Rp2040);
        d.configure_rp2040(on, false);
        d.write(0x60, 4, Normal).unwrap();
        assert!(!d.can_skip_nak(input(1)) || !on);
        assert_eq!(d.token(0, input(1)), Answer::Nak);
        d.write(0x60, 0, Normal).unwrap();
        let mut d: Controller = postcard::from_bytes(&postcard::to_allocvec(&d).unwrap()).unwrap();
        assert_eq!(
            d.token(1, setup()),
            if on { Answer::Nak } else { Answer::Ack }
        );
        d.reset();
        assert!(!matches!(d.variant, Silicon::Early { wedged: true, .. }));
    }
}

// RP2040 B.5.4. At 12 MHz the required 800 µs idle interval is 9600 bits.
#[test]
fn e5_busy_bus() {
    for on in [false, true] {
        let mut d = device(Variant::Rp2040);
        d.configure_rp2040(false, on);
        d.bus_reset(0);
        let mut other = input(1);
        other.address = 3;
        assert_eq!(d.token(125000, other), Answer::Silent);
        assert_eq!(
            d.token(134599, setup()),
            if on { Answer::Silent } else { Answer::Ack }
        );
        assert_eq!(d.token(144199, setup()), Answer::Ack);
    }
}

// The workaround of RP2040 B.5.4: the pads show J to the controller while the bus is busy.
#[test]
fn e5_idle_forced_on_the_digital_pads() {
    const CONNECTED: u32 = SIE_STATUS_CONNECTED;
    let status = |d: &mut Controller, at| d.read(0x50, at) & (CONNECTED | LINE_STATE);
    let mut d = device(Variant::Rp2040);
    d.configure_rp2040(false, true);
    assert_eq!(status(&mut d, 0), CONNECTED | LINE_STATE_J);
    d.bus_reset(0);
    assert_eq!(status(&mut d, 119999), 0);
    assert_eq!(status(&mut d, 120000), LINE_STATE_J);
    d.token(125000, setup());
    d.write(0x7c, 1 << 1, Normal).unwrap();
    d.write(0x80, 1 << 2, Normal).unwrap();
    d.write(0x74, 1 << 2 | 1 << 3, Normal).unwrap();
    d.set_digital_pads(1);
    assert!(d.pull_up());
    assert_eq!(d.token(130000, setup()), Answer::Silent);
    assert_eq!(status(&mut d, 134599), LINE_STATE_J);
    assert_eq!(d.next_due(), Some(134600));
    let mut d: Controller = restore(&d);
    assert_eq!(status(&mut d, 134600), CONNECTED | LINE_STATE_J);
    d.write(0x74, 1, Normal).unwrap();
    d.set_digital_pads(0);
    assert_eq!(d.token(134601, setup()), Answer::Ack);
}

// RP2040 B.5.5. The VL805 corrupts the ACK, ordinary timeouts remain retryable.
#[test]
fn e15_corrupted_ack() {
    for on in [true, false] {
        let mut d = device(Variant::Rp2040);
        assert!(!d.corrupt_in_ack(on));
        word(&mut d, 8, 0xa8000180);
        word(&mut d, 136, 0x8440);
        assert!(matches!(d.token(0, input(1)), Answer::Data(..)));
        d.handshake(1, false);
        assert!(matches!(d.token(2, input(1)), Answer::Data(..)));
        assert!(d.corrupt_in_ack(on));
        let mut d: Controller = restore(&d);
        assert_eq!(matches!(d.token(3, input(1)), Answer::Silent), on);
        if on {
            d.bus_reset(4);
            assert_eq!(d.token(5, setup()), Answer::Silent);
            d.reset();
            assert!(!matches!(d.variant, Silicon::Hung { .. }));
        } else {
            assert!(matches!(d.token(4, input(1)), Answer::Data(..)));
        }
    }
}

// RP2040 §§4.1.2.7.4–4.1.2.8.3, RP2350 §§12.7.3.7.4–12.7.3.8.3.
#[test]
fn iso_stride_and_no_handshake() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        for code in 0..4 {
            let mut d = device(v);
            word(&mut d, 8, 0xd4000200);
            word(&mut d, 0x88, 0x87ff8401 | code << 27);
            d.ram[0x200] = 42;
            let start = 0x200 + (128 << code);
            d.ram[start..start + 1023].fill(7);
            assert_eq!(
                d.token(0, input(1)),
                Answer::Data(Pid::Data0, Packet::new(&[42]).unwrap())
            );
            assert_eq!(d.read(0x58, 0), 0);
            let mut data = [0; 1023];
            assert_eq!(d.iso(1, 0, 0x81, &mut data), Some(1023));
            assert_eq!(data, [7; 1023]);
            assert_eq!(d.read(0x58, 1), 4);
            assert_eq!(d.read(0x5c, 1), 4);
            assert_eq!(d.read(0x50, 1) & SIE_STATUS_ACK_REC, 0);
            assert_eq!(d.token(2, input(1)), Answer::Silent);
            word(&mut d, 12, 0xe4000200);
            word(&mut d, 0x8c, 0x07ff0401 | code << 27);
            assert_eq!(d.token(3, out(1, Pid::Data0, &[9])), Answer::Silent);
            assert_eq!(d.iso(4, 0, 1, &mut [11; 1023]), Some(1023));
            assert_eq!(&d.ram[start..start + 1023], &[11; 1023]);
            assert_eq!(d.read(0x58, 4), 12);
            d.write(0x58, 8, Normal).unwrap();
            assert_eq!(d.read(0x5c, 4), 12);
        }
    }
}

// RP2040 §4.1.4 SIE_STATUS and RP2350 §12.7.2.2.4.
#[test]
fn injected_errors_preserve_ownership() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        for (error, flag) in [
            (BusError::Crc, 24),
            (BusError::BitStuff, 25),
            (BusError::Timeout, 27),
            (BusError::Sequence, 31),
        ] {
            let mut d = device(v);
            word(&mut d, 0x80, 0x8401);
            d.token(0, input(0));
            let mut d: Controller = restore(&d);
            d.inject_error(error);
            d.handshake(1, true);
            assert_ne!(d.read(0x50, 1) & (1 << flag), 0);
            assert_eq!(d.ram[0x81], 0x84);
            d.write(0x50, 1 << flag, Normal).unwrap();
            assert_eq!(d.read(0x50, 1) & (1 << flag), 0);
        }
    }
}
// RP2040 §4.1.2.3 and §4.1.2.10, RP2350 §12.7.3.3 and §12.7.3.10.
#[test]
fn phy_signals() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        let mut d = device(v);
        assert_eq!(d.read(0x7c, 0) >> 16 & 7, 3);
        d.write(0x80, 4, Normal).unwrap();
        assert!(!d.pull_up());
        d.write(0x7c, 2, Normal).unwrap();
        assert!(d.pull_up());
        d.write(0x4c, SIE_CTRL_DIRECT_EN | SIE_CTRL_DIRECT_DM, Normal)
            .unwrap();
        assert_eq!(d.read(0x50, 0) >> 2 & 3, 2);
        assert_eq!(d.read(0x7c, 0) >> 16 & 7, 4);
        d.write(0x78, 0x3c, Normal).unwrap();
        assert_eq!(d.read(0x50, 0) & 0x401, 0x401);
        if v == Variant::Rp2350 {
            d.write(0x7c, 1 << 24, Normal).unwrap();
            d.write(0x80, 7 << 16, Normal).unwrap();
            assert_eq!(d.read(0x50, 0) >> 2 & 3, 1);
            d.write(0x74, 17, Normal).unwrap();
            assert!(!d.pull_up());
        }
    }
}

// USB 2.0 §7.1.7.6, RP2040 §4.1.2.8.4, RP2350 §12.7.3.8.4.
#[test]
fn missing_sof_and_resume() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        let mut d = device(v);
        d.sof(42, 3);
        let mut d: Controller = restore(&d);
        assert_eq!(d.read(0x50, 36041) & 16, 0);
        assert_ne!(d.read(0x50, 36042) & 16, 0);
        d.write(0x4c, SIE_CTRL_RESUME, WriteKind::Set).unwrap();
        assert!(d.remote_wake);
        assert_eq!(d.read(0x50, 36042) & SIE_STATUS_RESUME, 0);
        d.bus_reset(36043);
        assert!(!d.remote_wake);
        assert_eq!(d.read(0x50, 36043) & 16, 0);
    }
}

// RP2040 §4.1.4 and RP2350 §12.7.5, USB_MUXING, USB_PWR and USBPHY overrides.
#[test]
fn warn_on_unmodelled_usb_configuration() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        let mut d = device(v);
        assert!(!d.needs_warning());
        for (reg, value) in [(0x78, 2), (0x80, 1 << 3), (0x80, 1 << 4)] {
            d.write(reg, value, Normal).unwrap();
            assert!(d.needs_warning());
            d.write(reg, 0, Normal).unwrap();
            assert!(!d.needs_warning());
        }
        d.write(0x74, 2, Normal).unwrap();
        assert!(d.needs_warning());
        d.write(0x74, 1, Normal).unwrap();
        d.write(0x84, 0, Normal).unwrap();
        assert!(d.needs_warning());
    }
}

// RP2040 §§4.1.2.8, 4.1.4 and RP2350 §§12.7.3.8, 12.7.5.
#[test]
fn reset_between_token_and_completion() {
    for v in [Variant::Rp2040, Variant::Rp2350] {
        for token in [input(0), out(0, Pid::Data0, &[3]), setup()] {
            let mut d = device(v);
            word(&mut d, 128, 0x8401);
            word(&mut d, 132, 0x0401);
            d.suspend(1);
            d.bus_reset(2);
            assert_eq!(d.read(0x50, 2) & 16, 0);
            d.token(3, token);
            let mut d: Controller = restore(&d);
            d.bus_reset(4);
            d.handshake(5, true);
            assert_eq!(d.read(0x58, 5), 0);
            assert_eq!(d.read(0x50, 5) & SIE_STATUS_SETUP_REC, 0);
            assert_eq!(d.ram[256], 0);
            assert_eq!(d.ram[129], 0x84);
            assert_eq!(d.ram[133], 4);
        }
    }
}

// RP2350 §12.7.2.2.3. K and SE0 wake the device without qualified resume.
#[test]
fn wake_fix_observes_rx_override() {
    for bits in [0, 2] {
        for enabled in [false, true] {
            let mut d = device(Variant::Rp2350);
            if !enabled {
                d.write(0x88, 128, WriteKind::Clr).unwrap()
            }
            d.suspend(0);
            d.write(0x7c, bits << 24, Normal).unwrap();
            d.write(0x80, 6 << 16, Normal).unwrap();
            assert_eq!(d.read(0x50, 0) & 16 == 0, enabled);
            assert_eq!(d.read(0x50, 0) & SIE_STATUS_RESUME, 0);
        }
    }
}

// RP2040 §4.1.2.9, RP2350 §12.7.3.9. EPx setup followed by descriptor IN.
fn host<const F: u64>(spec: &str) -> Link<F> {
    let mut l = Link::default();
    l.peer_input(spec, &[]).unwrap();
    for (offset, value) in [(0x74, 1), (0x40, 3), (0x4c, 0x8e00), (0x90, 1)] {
        l.write(REGS.start + offset, value, Normal).unwrap();
    }
    l.schedule(0, true, None);
    assert!(l.irq);
    l.write(REGS.start + 0x50, 768, Normal).unwrap();
    l.schedule(0, true, None);
    assert!(!l.irq);
    l
}
fn event<const F: u64>(l: &mut Link<F>) {
    let t = l.due;
    assert_ne!(t, u64::MAX);
    l.step(t);
    l.schedule(t, true, None);
}
fn descriptor<const F: u64>() {
    let mut l = host::<F>("cdc");
    for (offset, value) in [
        (0, 0x01000680),
        (4, 8 << 16),
        (128, 0x6408),
        (256, 0xa0000180),
    ] {
        l.write_word(DPRAM.start + offset, value);
    }
    l.write(REGS.start + 0x4c, 0x8f0b, Normal).unwrap();
    l.write(REGS.start + 0x4c, 0x8e44, Normal).unwrap();
    l.schedule(0, true, None);
    assert_eq!(l.due, F * 1000);
    event(&mut l);
    event(&mut l);
    let mut copy: Link<F> = restore(&l);
    copy.validate_restored().unwrap();
    copy.schedule(l.due - 1, true, None);
    for _ in 0..3 {
        event(&mut l);
        event(&mut copy);
    }
    assert_eq!(l, copy);
    assert_eq!(l.word(DPRAM.start + 0x180).unwrap() & 65535, 0x112);
    assert_eq!(l.word(DPRAM.start + 128), Some(0xe008));
    assert_eq!(l.read(REGS.start + 0x58, 0), 1);
    assert_ne!(l.read(REGS.start + 0x50, 0) & (1 << 18), 0);
}
#[test]
fn host_setup_and_in() {
    descriptor::<125>();
    descriptor::<150>();
}

// RP2040 B.5.2–3 and RP2350 §12.7.2.1. Read BUF0 even on the second IN.
#[test]
fn host_single_writeback() {
    for enabled in [true, false] {
        let mut l = host::<125>("cdc");
        l.port.e4 = enabled;
        for (offset, value) in [
            (0, 0x01000680),
            (4, 16 << 16),
            (128, 0x2408),
            (256, 0xa0000180),
        ] {
            l.write_word(DPRAM.start + offset, value);
        }
        l.write(REGS.start + 0x4c, 0x8e0b, Normal).unwrap();
        l.schedule(0, true, None);
        for _ in 0..4 {
            event(&mut l);
        }
        let t = 5000;
        l.write_word(DPRAM.start + 128, 0x4408);
        l.schedule(t, true, None);
        event(&mut l);
        event(&mut l);
        assert_eq!(
            l.word(DPRAM.start + 128),
            Some(if enabled { 0xc0084408 } else { 0xc008 })
        );
    }
}

// RP2350 §12.7.2.2.2, D.11.1 and RP2040 §4.1.2.10.
#[test]
fn frame_power_and_sync_loss() {
    let mut l = host::<150>("cdc");
    l.write(REGS.start + 0x44, 2047, Normal).unwrap();
    l.lose_host_status();
    event(&mut l);
    assert_eq!(l.read(REGS.start + 0x8c, 0) & 4, 0);
    assert_eq!(l.read(REGS.start + 0x48, 0), 0);
    event(&mut l);
    assert_eq!(l.read(REGS.start + 0x8c, 0) & 4, 4);
    assert_eq!(l.read(REGS.start + 0x48, 0), 1);
    l.power_inputs(1);
    assert_ne!(l.read(REGS.start + 0x50, 0) & 1024, 0);
    assert!(l.vbus_enabled());
    l.write(REGS.start + 0x78, 2, Normal).unwrap();
    l.schedule(300000, true, None);
    assert!(!l.vbus_enabled());
    assert_eq!(l.due, u64::MAX);
    assert_eq!(l.read(REGS.start + 0x50, 0) & 768, 0);
}

// RP2040 §4.1.2.9.1–4 and RP2350 §12.7.3.9.
fn configured<const F: u64>(spec: &str) -> Link<F> {
    let mut l = host::<F>(spec);
    l.write_word(DPRAM.start, 0x10900);
    l.write_word(DPRAM.start + 128, 0x6400);
    l.write_word(DPRAM.start + 256, 0xa0000180);
    l.write(REGS.start + 0x4c, 0x8e0b, Normal).unwrap();
    l.schedule(0, true, None);
    for _ in 0..4 {
        event(&mut l);
    }
    assert!(l.peer_state().unwrap().configured);
    l.write(REGS.start + 0x50, u32::MAX, Normal).unwrap();
    l.write(REGS.start + 0x58, u32::MAX, Normal).unwrap();
    l
}
#[test]
// RP2040 Table 416 and RP2350 Table 1304. The host interval takes the place of the
// device's NAK and STALL interrupt bits: 0x007 is 8 ms.
fn periodic_slot_fifteen_and_e3() {
    let mut l = configured::<125>("keyboard");
    l.port.e3 = true;
    l.write_word(DPRAM.start + 120, 0xac070180);
    l.write_word(DPRAM.start + 248, 0x4408);
    l.write(REGS.start + 60, 1 << 16, Normal).unwrap();
    l.write(REGS.start + 84, 1 << 15, Normal).unwrap();
    for _ in 0..3 {
        event(&mut l);
    }
    assert_eq!(l.read(REGS.start + 88, 0), 0);
    assert_eq!(l.read(REGS.start + 0x70, 0), 0);
    assert_eq!(l.read(REGS.start + 0x8c, 0) & (1 << 19), 0);
    assert_eq!(l.read(REGS.start + 72, 0), 1);
    l.peer_input("input", &[0, 0, 4, 0, 0, 0, 0, 0]).unwrap();
    while l.read(REGS.start + 88, 0) == 0 {
        event(&mut l);
    }
    assert_eq!(l.read(REGS.start + 72, 0), 9);
    assert_eq!(l.read(REGS.start + 88, 0), 1 << 30);
    assert_eq!(l.read(REGS.start + 92, 0), 1 << 30);
    assert_eq!(l.word(DPRAM.start + 384), Some(4 << 16));
}
#[test]
fn nak_stop_and_retry() {
    let mut l = configured::<150>("cdc");
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0x4440);
    l.write(REGS.start + 0x6c, 1 << 26, Normal).unwrap();
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(5000, true, None);
    event(&mut l);
    event(&mut l);
    assert_eq!(l.read(REGS.start + 0x6c, 0), 3 << 26);
    assert_ne!(l.read(REGS.start + 0x8c, 0) & 1 << 23, 0);
    l.write(REGS.start + 0x6c, 1 << 27 | 10 << 16, Normal)
        .unwrap();
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(8000, true, None);
    event(&mut l);
    let t = l.due;
    event(&mut l);
    assert_eq!(l.due - t, 1500);
    l.peer_input("input", b"test").unwrap();
    event(&mut l);
    l.bus_event(l.due - 1, BusEvent::Crc).unwrap();
    event(&mut l);
    assert_eq!(l.read(REGS.start + 0x110, 0), 1 << 4);
    assert_eq!(l.word(DPRAM.start + 128), Some(0x4440));
    assert_ne!(l.read(REGS.start + 0x50, 0) & 1 << 24, 0);
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(16000, true, None);
    event(&mut l);
    event(&mut l);
    assert_eq!(
        l.word(DPRAM.start + 384),
        Some(u32::from_le_bytes(*b"test"))
    );
}
#[test]
fn host_iso_no_ack() {
    let mut l = configured::<150>("iso");
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0xc404);
    l.write_word(DPRAM.start + 256, 0xa4000180);
    l.write_word(DPRAM.start + 384, 0x04030201);
    l.write(REGS.start + 0x4c, 0x8e05, Normal).unwrap();
    l.schedule(5000, true, None);
    event(&mut l);
    event(&mut l);
    assert_eq!(l.peer_state().unwrap().output, [1, 2, 3, 4]);
    assert_eq!(l.read(REGS.start + 0x50, 0) & (1 << 30 | 1 << 18), 1 << 18);
}

// RP2040 §4.1.2.9–10 and RP2350 §12.7.3.9–10.
#[test]
fn host_reset_suspend_resume() {
    let mut l = configured::<150>("cdc");
    assert_eq!(l.read(REGS.start + 80, 5000) & 12, 4);
    l.write(REGS.start + 76, 0xae00, Normal).unwrap();
    l.schedule(5000, true, None);
    assert_eq!(l.read(REGS.start + 80, 5000) & 12, 0);
    assert!(!l.peer_state().unwrap().configured);
    assert_eq!(l.due, 1505000);
    event(&mut l);
    assert_eq!(l.read(REGS.start + 80, 1505000) & 12, 4);
    l.write(REGS.start + 76, 0x8800, Normal).unwrap();
    l.schedule(1505000, true, None);
    event(&mut l);
    assert_eq!(l.due, u64::MAX);
    assert_ne!(l.read(REGS.start + 80, 1955000) & 16, 0);
    l.write(REGS.start + 76, 0x8e00, Normal).unwrap();
    l.schedule(1955000, true, None);
    assert_eq!(l.read(REGS.start + 80, 1955000) & 16, 0);
    assert_eq!(l.due, 2105000);
}

// RP2040 §4.1.2.9, RP2350 §12.7.3.9. EPx reuses a single DPRAM buffer.
fn bulk(l: &mut Link<150>, now: &mut u64, input: bool, toggle: &mut u32, bytes: &[u8]) {
    let buf = 384..384 + bytes.len();
    if input {
        l.device.ram[buf.clone()].fill(0xff);
    } else {
        l.device.ram[buf.clone()].copy_from_slice(bytes);
    }
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 256, 0xa8000180);
    let flags = if input { 0x4400 } else { 0xc400 };
    l.write_word(DPRAM.start + 128, flags | *toggle | bytes.len() as u32);
    l.write(
        REGS.start + 0x4c,
        if input { 0x8e09 } else { 0x8e05 },
        Normal,
    )
    .unwrap();
    l.schedule(*now, true, None);
    for _ in 0..5 {
        *now = l.due;
        event(l);
        if l.read(REGS.start + 88, 0) & 1 != 0 {
            assert_eq!(&l.device.ram[buf], bytes);
            l.write(REGS.start + 88, 1, Normal).unwrap();
            *toggle ^= 0x2000;
            return;
        }
    }
    panic!("EPx status {:#x}", l.read(REGS.start + 80, 0));
}

#[test]
fn host_cdc_bulk() {
    let mut l = configured::<150>("cdc");
    let mut now = 5000;
    bulk(&mut l, &mut now, false, &mut 0, b"echo");
    let output = l.peer_state().unwrap().output;
    assert_eq!(output, b"echo");
    l.peer_input("input", &output).unwrap();
    bulk(&mut l, &mut now, true, &mut 0, b"echo");
}

#[test]
fn host_storage_bulk() {
    let mut l = configured::<150>("storage");
    let (mut now, mut rx, mut tx) = (5000, 0, 0);
    for op in [0x2a, 0x28] {
        let mut cbw = [0; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[4] = 9;
        cbw[9] = 2;
        cbw[12] = if op == 0x28 { 128 } else { 0 };
        cbw[14] = 10;
        cbw[15] = op;
        cbw[20] = 1;
        cbw[23] = 1;
        bulk(&mut l, &mut now, false, &mut tx, &cbw);
        for i in 0..8 {
            if op == 0x28 {
                bulk(&mut l, &mut now, true, &mut rx, &[i; 64]);
            } else {
                bulk(&mut l, &mut now, false, &mut tx, &[i; 64]);
            }
        }
        bulk(&mut l, &mut now, true, &mut rx, b"USBS\x09\0\0\0\0\0\0\0\0");
        l = restore(&l);
    }
}

// RP2350 Tables 1320, 1332–36 and SIE_STATUS.RX_SHORT_PACKET.
#[test]
fn host_retry_and_short_in() {
    let mut l = configured::<150>("cdc");
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0x0440);
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(5000, true, None);
    event(&mut l);
    assert_ne!(l.read(REGS.start + 0x108, 0), 0);
    event(&mut l);
    assert_eq!(l.read(REGS.start + 0x6c, 0) >> 10 & 63, 1);
    l.peer_input("input", b"x").unwrap();
    event(&mut l);
    event(&mut l);
    assert_ne!(l.read(REGS.start + 0x8c, 0) & (1 << 20), 0);
    event(&mut l);
    assert_eq!(l.read(REGS.start + 0x104, 150000), 0);
}

// RP2040 §4.1.2.9 and RP2350 §12.7.3.9, EP_ABORT is device only.
// USB 2.0 §§7.1.18–19, 8.5. IN + NAK has no DATA or ACK.
#[test]
fn host_low_speed_retry() {
    let mut l = configured::<125>("keyboard");
    l.write(REGS.start + 0x60, 1, Normal).unwrap();
    assert_eq!(l.read(REGS.start + 0x64, 0), 0);
    l.write(REGS.start, 1 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0x4408);
    l.write(REGS.start + 0x6c, 7 | 20 << 16, Normal).unwrap();
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(40000, true, None);
    let start = l.due;
    event(&mut l);
    assert!((l.due - start).abs_diff(56 * 8 * 125 / 12) <= 1);
    let end = l.due;
    event(&mut l);
    assert_eq!(l.due - end, 7 * 125);
    l.write(REGS.start + 0x4c, 0x8e10, Normal).unwrap();
    l.schedule(end, true, None);
    assert_eq!(l.due, 125000);
}

// EP_STATUS_STALL_NAK is for devices (RP2040 §4.1.4, RP2350 §12.7.5); a host sees STALL_REC.
#[test]
fn host_stall_irq() {
    let mut l = host::<125>("cdc");
    l.write_word(DPRAM.start + 256, 0xa0020180);
    l.write_word(DPRAM.start + 128, 0x4408);
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(0, true, None);
    event(&mut l);
    event(&mut l);
    assert_ne!(l.word(DPRAM.start + 128).unwrap() & 0x800, 0);
    assert_eq!(l.read(REGS.start + 0x70, 0), 0);
    assert_ne!(l.read(REGS.start + 0x50, 0) & (1 << 29), 0);
    assert_eq!(l.read(REGS.start + 0x58, 0), 0);
}

// RP2350 Tables 1327, 1335. USB 2.0 §7.1.19 bounds response timeout.
#[test]
fn host_tuning_and_timeout() {
    for extra in [0, 1] {
        let mut l = Link::<150>::default();
        l.peer_input("cdc", &[]).unwrap();
        for (a, x) in [
            (0x88, 0xfa | extra << 2),
            (0x74, 1),
            (0x40, 3),
            (0x4c, 0x8e00),
        ] {
            l.write(REGS.start + a, x, Normal).unwrap();
        }
        l.schedule(0, true, None);
        assert_eq!(l.due, 13);
        event(&mut l);
        assert_eq!(l.read(REGS.start + 80, 13) & 768, 512);
        l.write(REGS.start, 3, Normal).unwrap();
        l.write(REGS.start + 76, 0x8e03, Normal).unwrap();
        l.schedule(25, true, None);
        let at = l.due;
        event(&mut l);
        assert!((l.due - at).abs_diff((35 + 2 + 35 + 64 + 16 + u64::from(extra)) * 150 / 12) <= 1);
        event(&mut l);
        assert_eq!(l.read(REGS.start + 0x10c, 0), 1);
        assert_ne!(l.read(REGS.start + 0x8c, 0) & (1 << 21), 0);
    }
}

// RP2040 §4.1.2.7.4 and RP2350 §12.7.3.7.4, unsuccessful periodic EPx IN.
#[test]
fn host_interrupt_failure_full() {
    let mut l = host::<125>("cdc");
    l.write_word(DPRAM.start + 256, 0xac000180);
    l.write_word(DPRAM.start + 128, 0x4408);
    l.write(REGS.start, 1, Normal).unwrap();
    l.write(REGS.start + 0x4c, 0x8e09, Normal).unwrap();
    l.schedule(0, true, None);
    event(&mut l);
    event(&mut l);
    assert_eq!(l.word(DPRAM.start + 128).unwrap() & 0x8400, 0x8000);
}

// RP2040 §4.1.2.9.3 and RP2350 §12.7.3.9.3, BUFF_CPU_SHOULD_HANDLE.
#[test]
fn host_double_out() {
    let mut l = configured::<150>("cdc");
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 256, 0xe8000180);
    l.write_word(DPRAM.start + 128, 0xe4018401);
    l.write(REGS.start + 0x4c, 0x8e05, Normal).unwrap();
    l.schedule(5000, true, None);
    for _ in 0..4 {
        event(&mut l);
    }
    for second in [0, 1] {
        assert_eq!(l.read(REGS.start + 88, 0), 1);
        assert_eq!(l.read(REGS.start + 92, 0), second);
        l.write(REGS.start + 88, 1, Normal).unwrap();
    }
    assert_eq!(l.read(REGS.start + 88, 0), 0);
}

// RP2040 §4.1.4 and RP2350 §12.7.5, MAIN_CTRL and USBPHY_DIRECT_OVERRIDE.
#[test]
fn host_live_power_and_simulation() {
    let mut l = host::<150>("cdc");
    l.write(REGS.start + 0x80, 1 << 9, Normal).unwrap();
    l.write(REGS.start + 0x7c, 1 << 12, Normal).unwrap();
    l.schedule(0, true, None);
    assert_eq!(l.read(REGS.start + 80, 0) & 768, 0);
    l.write(REGS.start + 0x80, 0, Normal).unwrap();
    l.write(REGS.start + 64, 0x80000003, Normal).unwrap();
    l.schedule(0, true, None);
    assert!(l.due < 150000);
    assert!(!l.needs_warning());
}

// RP2040 §4.1.2.9.4 and RP2350 §12.7.3.9.4. Background polls can use a retry gap.
#[test]
fn host_retry_across_frame() {
    let mut l = configured::<150>("cdc");
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0x4440);
    l.write_word(DPRAM.start + 8, 0xac000180);
    l.write_word(DPRAM.start + 136, 0x4408);
    l.write(REGS.start + 4, 1 << 16, Normal).unwrap();
    l.write(REGS.start + 84, 2, Normal).unwrap();
    l.write(REGS.start + 108, 1023 << 16, Normal).unwrap();
    l.write(REGS.start + 76, 0x8e09, Normal).unwrap();
    l.schedule(5000, true, None);
    event(&mut l);
    let retry = l.due + 1023 * 150;
    for _ in 0..4 {
        event(&mut l);
    }
    // SOF and the unanswered background poll fit before the retry.
    assert_eq!(l.due, retry);
}

// RP2040 §4.1.2.9.2–3, RP2350 §12.7.3.9.2–3 and USB 2.0 §8.5.5.
// An ISO IN reserves the actual data phase. ISO OUT cannot observe a missing listener.
#[test]
fn host_iso_short_and_unanswered() {
    let mut l = configured::<150>("iso");
    l.peer_input("input", b"data").unwrap();
    l.write(REGS.start, 2 << 16, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0x6440);
    l.write_word(DPRAM.start + 256, 0xa4000180);
    l.write(REGS.start + 76, 0x8e09, Normal).unwrap();
    l.schedule(5000, true, None);
    let start = l.due;
    event(&mut l);
    assert_eq!(l.due - start, 104 * 150 / 12);
    let mut copy: Link<150> = restore(&l);
    copy.validate_restored().unwrap();
    copy.schedule(start, true, None);
    event(&mut l);
    event(&mut copy);
    assert_eq!(l, copy);
    assert_eq!(l.word(DPRAM.start + 128), Some(0xc004));
    l.write(REGS.start, 2 << 16 | 1, Normal).unwrap();
    l.write_word(DPRAM.start + 128, 0xc404);
    l.write(REGS.start + 76, 0x8e05, Normal).unwrap();
    l.schedule(8000, true, None);
    event(&mut l);
    event(&mut l);
    assert_eq!(l.word(DPRAM.start + 128), Some(0x4004));
    assert_eq!(l.read(REGS.start + 80, 0) & (1 << 27), 0);
}

// RP2350 Tables 1332–33. RAW runs at 48 MHz even between FS bit boundaries.
#[test]
fn phy_counter_resolution() {
    let mut l = host::<150>("cdc");
    for tick in [4, 7, 10, 150000, 7_000_000] {
        assert_eq!(
            l.read(REGS.start + 256, tick),
            (tick * 48 / 150) as u32 & 0x1fffff
        );
    }
    event(&mut l);
    assert_eq!(l.read(REGS.start + 260, 150000), 0);
}

// RP2350 Table 1327 and §12.7.2.2.4. An EOP can end error recovery early.
#[test]
fn host_bitstuff_recovery() {
    for fix in [false, true] {
        let mut l = host::<150>("cdc");
        if !fix {
            l.write(REGS.start + 0x88, 32, WriteKind::Clr).unwrap();
        }
        l.write(REGS.start + 76, 0x8e03, Normal).unwrap();
        l.schedule(0, true, None);
        event(&mut l);
        let end = l.due;
        l.bus_event(end - 1, BusEvent::BitStuff).unwrap();
        l.schedule(end - 1, true, None);
        assert_eq!(l.due - end, if fix { 0 } else { 100 });
        event(&mut l);
        assert_ne!(l.read(REGS.start + 80, 0) & (1 << 25), 0);
    }
}

// RP2350 Tables 1322, 1324–25. The polarity switch precedes speed detection.
#[test]
fn host_swapped_lines_and_override() {
    let mut l = host::<150>("cdc");
    l.write(REGS.start + 116, 0x80000001, Normal).unwrap();
    l.schedule(0, true, None);
    assert_eq!(l.read(REGS.start + 80, 0) & 780, 256 | 8);
    l.write(REGS.start + 128, 3 << 17, Normal).unwrap();
    l.schedule(0, true, None);
    assert_eq!(l.read(REGS.start + 80, 0) & 780, 0);
}
