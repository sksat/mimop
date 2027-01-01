//! WCH EVT programs remain external. PIOC §§3.2, 5.7–8, 5.12–17.
//! Sample the resolved pins once per HCLK, with pull-ups on released lines.
use super::*;

struct Rig(Fabric);
impl Rig {
    fn load(file: &str) -> Option<Self> {
        let path = std::path::PathBuf::from(std::env::var_os("MIMOP_PIOC_EXAMPLES")?)
            .join("EVT/EXAM/PIOC")
            .join(file);
        let bin = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut f = Fabric::default();
        f.ram[0x4000..][..bin.len()].copy_from_slice(&bin);
        f.pioc_access(28, 1, Some(13)).unwrap();
        let mut r = Self(f);
        r.run(200, 3);
        Some(r)
    }
    fn command(&mut self, cmd: u32) {
        self.0.pioc_access(30, 1, Some(cmd)).unwrap();
    }
    fn tick(&mut self, pull: u8) -> u8 {
        let p = &mut self.0.pioc;
        let dir = p.sfr[10] & 3;
        let pins = (p.output() & dir) | (pull & !dir);
        p.step(&self.0.ram, pins).unwrap();
        pins
    }
    fn run(&mut self, n: usize, pull: u8) {
        for _ in 0..n {
            self.tick(pull);
        }
    }
    fn pulses(&mut self, n: usize, high: bool) -> Vec<usize> {
        let mut widths = vec![];
        let mut width = 0;
        for _ in 0..n {
            if (self.tick(3) & 1 != 0) == high {
                width += 1;
            } else if width > 0 {
                widths.push(width);
                width = 0;
            }
        }
        widths
    }
}

#[test]
fn ws2812() {
    let Some(mut r) = Rig::load("1_Wire/Asm/RGB1W.BIN") else {
        return;
    };
    r.0.pioc.data[..3].copy_from_slice(&[0x94, 0xb2, 0x67]);
    r.command(3);
    let widths = r.pulses(10000, true);
    assert_eq!(widths.len(), 25);
    assert!(widths[1..].iter().all(|n| matches!(n,12..=22|34..=45)));
    assert_eq!(
        widths
            .iter()
            .rev()
            .take(24)
            .rev()
            .fold(0, |v, &n| v * 2 + i32::from(n > 30)),
        0x94b267
    );
}

#[test]
fn ds1820() {
    let Some(mut r) = Rig::load("1_Wire/Asm/RGB1W.BIN") else {
        return;
    };
    r.command(0x41);
    let reset = r.pulses(26000, false);
    assert!(reset[0] >= 480 * 48);
    r.run(5000, 2);
    let widths = r.pulses(80000, false);
    assert_eq!(widths.len(), 16);
    assert_eq!(
        widths
            .iter()
            .enumerate()
            .fold(0, |v, (i, &n)| v | (u32::from(n < 15 * 48) << i)),
        0x44cc
    );
}

#[test]
fn single_wire() {
    let Some(mut r) = Rig::load("PIOC_Single_Wire/Asm/PIOC_Single_Wire.BIN") else {
        return;
    };
    r.run(130000, 3);
    let data = &mut r.0.pioc.data;
    data[0] = 12;
    data[3] = 0x36;
    data[4..8].copy_from_slice(&0x1eaf3928u32.to_le_bytes());
    r.command(0x33);
    let widths = r.pulses(20000, false);
    assert_eq!(widths.len(), 42);
    assert_eq!(widths.iter().filter(|&&n| n < 20).count() % 2, 0);
    assert_eq!(
        widths
            .iter()
            .take(41)
            .fold(0u64, |v, &n| v * 2 + u64::from(n < 20)),
        0x16d1eaf3928
    );
}

#[test]
fn uart() {
    let Some(mut r) = Rig::load("PIOC_UART/Ams/PIOC_UART.BIN") else {
        return;
    };
    let data = &mut r.0.pioc.data;
    data[0] = 0x25;
    data[1] = 0u8.wrapping_sub(102);
    data[2] = 54;
    data[3] = 0xe0;
    data[7] = 1;
    data[8] = 0xa6;
    data[24] = 1;
    r.command(0x33);
    let samples: Vec<_> = (0..8000).map(|_| r.tick(3) & 2 != 0).collect();
    let start = samples.iter().position(|&x| !x).unwrap();
    let bit = |i: usize| samples[start + (2 * i + 1) * 48000000 / 230400];
    assert!(bit(9));
    assert_eq!((0..8).fold(0, |v, i| v | (u8::from(bit(i + 1)) << i)), 0xa6);
}

#[test]
fn nec() {
    let Some(mut r) = Rig::load("PIOC_NEC/Asm/PIOC_NEC.BIN") else {
        return;
    };
    r.command(0x33);
    r.run(4800, 3);
    r.run(9000 * 48, 2);
    r.run(4500 * 48, 3);
    for b in [0x34u8, 0xcb, 0x69, 0x96] {
        for i in 0..8 {
            r.run(560 * 48, 2);
            r.run(
                if b & (1 << i) == 0 {
                    560 * 48
                } else {
                    1690 * 48
                },
                3,
            );
        }
    }
    r.run(560 * 48, 2);
    assert_eq!(r.0.pioc.sfr[29], 128);
    assert_eq!(&r.0.pioc.data[8..12], &[0x69, 0x96, 0xd3, 0x2c]);
}

#[test]
fn i2c() {
    let Some(mut r) = Rig::load("PIOC_IIC/Asm/PIOC_IIC.BIN") else {
        return;
    };
    let data = &mut r.0.pioc.data;
    data[0] = 7;
    data[1] = 196;
    data[3] = 0x56;
    data[4] = 1;
    data[6] = 1;
    data[8] = 0xd6;
    r.command(0x33);
    let mut prev = 3;
    let mut bits = vec![];
    for _ in 0..6000 {
        let pins = r.tick(
            if bits.len() % 9 == 8
                || (!bits.is_empty() && bits.len().is_multiple_of(9) && prev & 1 != 0)
            {
                1
            } else {
                3
            },
        );
        if prev & 1 == 0 && pins & 1 != 0 {
            bits.push(pins >> 1);
        }
        prev = pins;
    }
    let bytes: Vec<_> = bits
        .as_chunks::<9>()
        .0
        .iter()
        .map(|b| b[..8].iter().fold(0, |v, x| v * 2 + x))
        .collect();
    assert_eq!(bytes, [0x56, 0xd6]);
}
