// RM0008 §25.3, RM0383 §20.3, RM0390 §26, RM0444 §35.5, RM0351 §42.4.
use mimop::time::Tick;
use mimop_stm32_common::ip::{
    spi::{bit::*, reg::*, *},
    spi_v2::{SpiV2, SpiV2Capabilities},
};
use serde::{Serialize, de::DeserializeOwned};

fn pair<I: Generation + Serialize + DeserializeOwned>(
    mut m: Controller<I>,
    mut s: Controller<I>,
    mode: u32,
) {
    m.write(CR2, CR2_SSOE | 0x1700, !0, Tick(0));
    s.write(CR2, 0x1700, !0, Tick(0));
    s.write(CR1, mode | CR1_SPE, !0, Tick(0));
    s.write(DR, 0x93, 255, Tick(0));
    m.write(CR1, mode | CR1_SPE | CR1_MSTR, !0, Tick(0));
    m.write(DR, 0x56, 255, Tick(0));
    m.observe_frame();
    for t in 1..=16 {
        assert_eq!(m.next_event(), Some(Tick(t)));
        m.sync_wired(Tick(t), &mut s);
        if t == 7 {
            let bytes = serde_json::to_vec(&(&m, &s)).unwrap();
            (m, s) = serde_json::from_slice(&bytes).unwrap();
        }
    }
    assert_eq!(m.read(DR, Tick(16)) & 255, 0x93);
    assert_eq!(s.read(DR, Tick(16)) & 255, 0x56);
    assert_eq!(m.next_event(), None);
}
#[test]
fn all_motorola_modes() {
    for mode in 0..4 {
        for lsb in [0, CR1_LSBFIRST] {
            pair(Spi::new(), Spi::new(), mode | lsb);
            pair(
                SpiV2::new(SpiV2Capabilities::I2S),
                SpiV2::new(SpiV2Capabilities::I2S),
                mode | lsb,
            );
        }
    }
}
#[test]
fn asynchronous_release_and_fault() {
    let mut s = Spi::new();
    s.write(CR1, CR1_SPE, !0, Tick(0));
    for _ in 0..4 {
        s.slave_pads(false, false, true);
        s.slave_pads(false, true, true);
    }
    s.slave_pads(true, true, false);
    assert_eq!(s.read(SR, Tick(4)) & (SR_RXNE | SR_BSY), 0);
    s.write(CR1, CR1_SPE | CR1_MSTR, !0, Tick(4));
    s.slave_pads(false, false, false);
    assert_ne!(s.read(SR, Tick(4)) & SR_MODF, 0);
}

// RM0383 §20.3 slave start sequence and RM0444 §35.5.8. Selection can precede DR.
#[test]
fn slave_loads_on_first_clock() {
    fn check<I: Generation>(mut s: Controller<I>, mode: u32) {
        let idle = mode & CR1_CPOL != 0;
        s.write(CR2, 0x1700, !0, Tick(0));
        s.write(CR1, mode | CR1_SPE, !0, Tick(0));
        assert_eq!(s.slave_pads(false, idle, false), None);
        assert_eq!(s.read(SR, Tick(0)) & SR_BSY, 0);
        s.write(DR, 0x93, 255, Tick(1));
        if mode & CR1_CPHA == 0 {
            assert_eq!(s.slave_pads(false, idle, false), Some(true));
        }
        s.slave_pads(true, idle, false);
        s.slave_pads(false, idle, false);
        let mut received = 0u8;
        for _ in 0..8 {
            let first = s.slave_pads(false, !idle, false);
            let second = s.slave_pads(false, idle, false);
            let bit = if mode & CR1_CPHA == 0 { first } else { second };
            received = received << 1 | u8::from(bit.unwrap());
        }
        assert_eq!(received, 0x93);
    }
    for mode in 0..4 {
        check(Spi::new(), mode);
        check(SpiV2::new(SpiV2Capabilities::I2S), mode);
    }
}
