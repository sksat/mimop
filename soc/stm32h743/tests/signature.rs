mod common;
use common::*;
use mimop_stm32h743::system::Stm32h743System;

#[test]
fn device_signature_is_read_only_and_visible_to_debugger() {
    let mut s = Stm32h743System::new(None);
    let uid = 0x1ff1_e800;
    for (offset, value) in [
        (0, 0x0023_0012u32),
        (4, 0x5345_5707),
        (8, 0x3130_3053),
        (0x80, 0x800),
        (0xc0, 0x4837_3433),
    ] {
        let a = uid + offset;
        let b = s.bus_mut();
        assert!(b.write32(&(), a, 0).is_err());
        assert_eq!(r(b, a), value);
        for i in 0..4 {
            assert_eq!(b.read8(&(), a + i).unwrap(), (value >> (8 * i)) as u8);
            if i % 2 == 0 {
                assert_eq!(b.read16(&(), a + i).unwrap(), (value >> (8 * i)) as u16);
            }
        }
        assert_eq!(s.peek(a, 4), Some(value));
        assert_eq!(s.cpu_read32(a), Ok(value));
    }
    assert!(s.bus_mut().read32(&(), uid + 12).is_err());
}

#[test]
fn h753_line_id() {
    let mut s = Stm32h743System::with_part(mimop_stm32h743::Part::H753, None);
    assert_eq!(s.cpu_read32(0x1ff1e8c0), Ok(0x48373533));
    assert_eq!(s.peek(0x1ff1e8c1, 1), Some(0x35));
}

#[test]
fn adc_factory_words() {
    let mut b = bus();
    for (offset, mv) in [(32, 620), (64, 820), (96, 1216)] {
        assert_eq!(
            b.read16(&(), 0x1ff1e800 + offset).unwrap() as u32,
            mv * 65536 / 3300
        );
    }
    for i in 0..3 {
        for j in 0..6 {
            assert_eq!(r(&mut b, 0x1ff1ec00 + i * 32 + j * 4), 1);
        }
    }
}
