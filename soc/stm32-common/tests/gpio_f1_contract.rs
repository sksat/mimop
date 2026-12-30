use mimop_stm32_common::ip::gpio::PinDrive::*;
use mimop_stm32_common::ip::gpio_f1::{
    GpioF1Port, GpioF1PortCapabilities, GpioF1PortInstance, PinMode, bit::LCKR_LCKK as KEY, reg::*,
};
use proptest::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Port {
    Full,
    Partial,
}

impl GpioF1PortInstance for Port {
    fn capabilities(self) -> GpioF1PortCapabilities {
        match self {
            Self::Full => GpioF1PortCapabilities {
                crl: 0x4444_4444,
                crh: 0x4444_4444,
                pads: !0,
            },
            Self::Partial => GpioF1PortCapabilities {
                crl: 0x4444_4440,
                crh: 0x8444_4444,
                pads: 0xe000,
            },
        }
    }
}
type Gpio = GpioF1Port<Port>;

#[test]
fn reset_and_register_widths() {
    let mut g = Gpio::new(Port::Full);
    assert_eq!(g.read(IDR), 0);
    assert_eq!(g.read(ODR), 0);
    for cr in [CRL, CRH] {
        assert_eq!(g.read(cr), 0x4444_4444);
        for value in [!0, 0, 0x7654_3210, 0xfedc_ba98] {
            g.write(cr, value, !0);
            assert_eq!(g.read(cr), value);
        }
    }
    g.reset_registers(Port::Full);
    g.write(IDR, !0, !0);
    assert_eq!(g.read(IDR), 0);
    g.write(ODR, !0, !0);
    assert_eq!(g.read(ODR), 0xffff);
}

#[test]
fn modes_and_pad_resolution() {
    let mut g = Gpio::new(Port::Full);
    let up = PinMode::InputPull { up: true };
    let down = PinMode::InputPull { up: false };
    let gp_pp = PinMode::OutputGp { open_drain: false };
    let gp_od = PinMode::OutputGp { open_drain: true };
    let af_pp = PinMode::OutputAf { open_drain: false };
    let af_od = PinMode::OutputAf { open_drain: true };
    for (nibble, odr, af, external, mode, drive, high) in [
        (0, 1, None, Some(true), PinMode::Analog, Undriven, false),
        (4, 1, None, None, PinMode::InputFloating, Undriven, false),
        (
            4,
            0,
            None,
            Some(true),
            PinMode::InputFloating,
            Undriven,
            true,
        ),
        (8, 0, None, None, down, PullDown, false),
        (8, 0, None, Some(true), down, PullDown, true),
        (8, 1, None, None, up, PullUp, true),
        (8, 1, None, Some(false), up, PullUp, false),
        (1, 1, Some(false), Some(false), gp_pp, High, true),
        (2, 0, None, Some(true), gp_pp, Low, false),
        (5, 0, None, Some(true), gp_od, Low, false),
        (6, 1, None, Some(false), gp_od, Undriven, false),
        (7, 1, None, Some(true), gp_od, Undriven, true),
        (9, 1, None, None, af_pp, Undriven, false),
        (10, 1, Some(false), Some(true), af_pp, Low, false),
        (11, 0, Some(true), Some(false), af_pp, High, true),
        (13, 1, Some(false), Some(true), af_od, Low, false),
        (14, 0, Some(true), Some(true), af_od, Undriven, true),
        (15, 0, None, Some(false), af_od, Undriven, false),
    ] {
        g.write(CRL, nibble, !0);
        g.write(ODR, odr, !0);
        g.set_external(0, external);
        g.set_af_output(0, af);
        assert_eq!(g.pin_mode(0), mode);
        assert_eq!(g.drive()[0], drive);
        assert_eq!(g.pad_levels(), u16::from(high));
        assert_eq!(g.read(IDR), u32::from(high));
    }
}

#[test]
fn reserved_input_is_visible_immediately_until_reconfigured() {
    let mut g = Gpio::new(Port::Full);
    g.write(CRH, 0xc000_0000, 0xff);
    assert_eq!(g.unsupported(), None);
    g.write(CRH, 0xc000_0000, 0xff00_0000);
    assert!(g.unsupported().is_some());
    assert_eq!(g.read(CRH), 0xc044_4400);
    assert_eq!(g.pin_mode(15), PinMode::Reserved);
    g.write(CRL, 0xc, !0);
    g.write(CRH, 0xd000_0000, !0);
    assert!(g.unsupported().is_some());
    g.write(CRL, 0, !0);
    assert_eq!(g.unsupported(), None);
}

#[test]
fn selected_lanes_and_atomic_set_priority() {
    let mut g = Gpio::new(Port::Full);
    g.write(CRH, 0x1234_5678, 0xff00);
    assert_eq!(g.read(CRH), 0x4444_5644);
    g.write(CRH, 0x1234_5678, 0xffff_0000);
    assert_eq!(g.read(CRH), 0x1234_5644);
    g.write(BSRR, 0x0003_ff03, !0);
    assert_eq!(g.read(ODR), 0xff03);
    g.write(BSRR, !0, 0xff00_0000);
    assert_eq!(g.read(ODR), 3);
    g.write(BSRR, 0x0002_ffff, 0xffff_0000);
    assert_eq!(g.read(ODR), 1);
    g.write(BRR, !0, 0xff00);
    assert_eq!(g.read(ODR), 1);
    g.write(BRR, 1, !0);
    assert_eq!(g.read(ODR), 0);
    assert_eq!(g.read(BSRR), 0);
    assert_eq!(g.read(BRR), 0);
}

#[test]
fn lock_freezes_only_selected_nibbles_until_reset() {
    let mut g = Gpio::new(Port::Full);
    let pins = 0x8002;
    for v in [KEY | pins, pins, KEY | pins] {
        g.write(LCKR, v, !0);
    }
    assert_eq!(g.config(LCKR), pins);
    assert_eq!(g.read(LCKR), pins);
    assert_eq!(g.read(LCKR), KEY | pins);
    g.write(LCKR, 0, !0);
    g.write(LCKR, 0, 0xffff);
    assert_eq!(g.read_lanes(LCKR, 0xff), KEY | pins);
    g.write(CRL, !0, !0);
    g.write(CRH, 0xc000_0000, !0);
    assert_eq!(g.read(CRL), 0xffff_ff4f);
    assert_eq!(g.read(CRH), 0x4000_0000);
    assert_eq!(g.unsupported(), None);
    g.write(ODR, pins, !0);
    assert_eq!(g.read(ODR), pins);
    g.reset_registers(Port::Full);
    assert_eq!(g.read(LCKR), 0);
    g.write(CRL, 0, !0);
    assert_eq!(g.read(CRL), 0);
}

#[test]
fn incorrect_or_partial_lock_steps_abort() {
    let sequence = [KEY | 1, 1, KEY | 1];
    for step in 0..=3 {
        for lanes in [!0, 0xff, 0xffff] {
            for replacement in [None, Some(1), Some(KEY | 1), Some(2), Some(KEY | 2)] {
                if lanes == !0 && replacement == sequence.get(step).copied() {
                    continue;
                }
                let mut g = Gpio::new(Port::Full);
                for (i, &v) in sequence.iter().enumerate().take(step) {
                    g.write(LCKR, v, !0);
                    assert_eq!(g.config(LCKR), u32::from(i > 0), "step {i}");
                }
                match replacement {
                    None => {
                        g.read_lanes(LCKR, lanes);
                    }
                    Some(v) => g.write(LCKR, v, lanes),
                }
                for &v in sequence.iter().skip(step + 1) {
                    g.write(LCKR, v, !0);
                }
                g.read(LCKR);
                assert_eq!(g.read(LCKR) & KEY, 0, "{step} {lanes:x} {replacement:?}");
                g.write(CRL, 0, !0);
                assert_eq!(g.read(CRL), 0);
            }
        }
    }
}

#[test]
fn unbonded_registers_and_custom_reset() {
    let mut g = Gpio::new(Port::Partial);
    assert_eq!(g.read(CRL), 0x4444_4440);
    assert_eq!(g.read(CRH), 0x8444_4444);
    g.set_external(1, Some(true));
    g.set_af_output(2, Some(true));
    assert_eq!(g.external_inputs()[1], None);
    g.write(CRL, 0x941, !0);
    g.write(ODR, 7, !0);
    assert_eq!(g.read(CRL), 0x941);
    assert_eq!(g.read(ODR), 7);
    assert_eq!(g.read(IDR), 0);
    assert_eq!(g.drive()[..13], [Undriven; 13]);
}

#[test]
fn snapshot_preserves_connections_and_pending_lock() {
    let mut g = Gpio::new(Port::Full);
    g.set_external(1, Some(true));
    g.set_af_output(0, Some(true));
    g.write(CRL, 0x49, !0);
    g.write(LCKR, KEY | 1, !0);
    let mut restored: Gpio = serde_json::from_slice(&serde_json::to_vec(&g).unwrap()).unwrap();
    assert!(restored.valid_saved_state(Port::Full));
    assert!(!restored.valid_saved_state(Port::Partial));
    restored.write(LCKR, 1, !0);
    restored.write(LCKR, KEY | 1, !0);
    restored.read(LCKR);
    restored.write(CRL, 0x40, !0);
    assert_eq!(restored.read(IDR), 3);
    restored.reset_registers(Port::Full);
    assert_eq!(restored.read(IDR), 2);
    restored.write(CRL, 0x49, !0);
    assert_eq!(restored.read(IDR), 3);
}

#[derive(Debug)]
enum Action {
    Write(u32, u32, u32),
    External(usize, Option<bool>),
    Af(usize, Option<bool>),
}

fn action() -> impl Strategy<Value = Action> {
    let offsets = prop::sample::select(vec![CRL, CRH, IDR, ODR, BSRR, BRR, LCKR]);
    let lanes = prop::sample::select(vec![
        !0,
        0xffff,
        0xffff_0000,
        0xff,
        0xff00,
        0xff_0000,
        0xff00_0000,
    ]);
    let hook = (0usize..16, any::<Option<bool>>());
    prop_oneof![
        4 => (offsets, any::<u32>(), lanes).prop_map(|(r,v,l)| Action::Write(r,v,l)),
        1 => hook.clone().prop_map(|(pin,level)| Action::External(pin,level)),
        1 => hook.prop_map(|(pin,level)| Action::Af(pin,level)),
    ]
}

fn reference_levels(g: &Gpio, host: &[Option<bool>; 16], af: &[Option<bool>; 16]) -> u16 {
    let mut expected = 0;
    for i in 0..16 {
        let code = (g.config(if i < 8 { CRL } else { CRH }) >> (4 * (i % 8))) & 15;
        let odr = g.config(ODR) & (1 << i) != 0;
        let high = match code {
            0 => false,
            4 | 12 => host[i].unwrap_or(false),
            8 => host[i].unwrap_or(odr),
            1..=3 => odr,
            5..=7 => odr && host[i] == Some(true),
            9..=11 => af[i].or(host[i]).unwrap_or(false),
            13..=15 => af[i] != Some(false) && host[i] == Some(true),
            _ => unreachable!(),
        };
        if high {
            expected |= 1 << i;
        }
    }
    expected
}

proptest! {
    #[test]
    fn pad_levels_follow_registers_and_hooks(actions in prop::collection::vec(action(), 1..100)) {
        let mut g = Gpio::new(Port::Full);
        let mut host = [None; 16];
        let mut af = [None; 16];
        for action in actions {
            match action {
                Action::Write(offset, value, lanes) => g.write(offset, value, lanes),
                Action::External(pin, level) => {
                    g.set_external(pin, level);
                    host[pin] = level;
                }
                Action::Af(pin, level) => {
                    g.set_af_output(pin, level);
                    af[pin] = level;
                }
            }
            prop_assert_eq!(g.pad_levels(), reference_levels(&g, &host, &af));
        }
    }
}

#[test]
fn forced_drive_bypasses_mode_but_preserves_external_resolution() {
    let mut g = Gpio::new(Port::Full);
    g.write(CRL, 1, !0);
    g.set_forced_drive(0, Some(PullUp));
    g.set_forced_drive(1, Some(Undriven));
    g.set_external(1, Some(true));
    assert_eq!(g.read(IDR), 3);
    g.set_external(0, Some(false));
    assert_eq!(g.read(IDR), 2);
    g.reset_registers(Port::Full);
    assert_eq!(g.drive()[0], PullUp);
    g.set_forced_drive(0, None);
    assert_eq!(g.drive()[0], Undriven);
}

#[test]
fn key_writes_compare_without_changing_visible_pins() {
    let mut g = Gpio::new(Port::Full);
    g.write(LCKR, 4, !0);
    g.write(LCKR, KEY | 1, !0);
    assert_eq!(g.config(LCKR), 4);
    g.write(LCKR, 1, !0);
    assert_eq!(g.config(LCKR), 1);
    g.write(LCKR, KEY | 2, !0);
    assert_eq!(g.read(LCKR), 1);
    assert_eq!(g.read(LCKR), 1);
}

#[test]
fn analog_cs_sees_external_drive_while_idr_stays_low() {
    let mut g = Gpio::new(Port::Full);
    g.write(CRL, 0, !0);
    for level in [None, Some(false), Some(true)] {
        g.set_external(0, level);
        assert_eq!(g.cs_levels() & 1 != 0, level != Some(false));
        assert_eq!(g.read(IDR) & 1, 0);
    }
}
