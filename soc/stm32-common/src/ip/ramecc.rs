//! RM0433 §3.4. RAM error correction and monitoring.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug)]
pub enum RamError {
    Single,
    Double,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
struct Monitor {
    cr: u32,
    sr: u32,
    far: u32,
    data: [u32; 2],
    syndrome: u8,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Ramecc {
    ier: u32,
    monitors: [Monitor; 5],
}

impl Ramecc {
    pub fn implemented(offset: u32, count: usize) -> bool {
        offset == 0
            || (1..=count).contains(&((offset / 32) as usize))
                && matches!(offset % 32, 0 | 4 | 8 | 12 | 16 | 20)
    }
    pub fn read(&self, offset: u32) -> u32 {
        if offset == 0 {
            return self.ier;
        }
        let m = &self.monitors[(offset / 32 - 1) as usize];
        match offset % 32 {
            0 => m.cr,
            4 => m.sr,
            8 => m.far,
            12 => m.data[0],
            16 => m.data[1],
            20 => m.syndrome.into(),
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32) {
        if offset == 0 {
            self.ier = value & 15;
            return;
        }
        let m = &mut self.monitors[(offset / 32 - 1) as usize];
        match offset % 32 {
            0 => m.cr = value & 0x3c,
            4 => m.sr &= value, // MxSR flags clear on zero.
            _ => {}
        }
    }
    pub fn report(&mut self, index: usize, word: u32, data: [u32; 2], error: RamError) {
        self.capture(index, word, data, error, 0, false)
    }
    pub fn capture(
        &mut self,
        index: usize,
        word: u32,
        data: [u32; 2],
        error: RamError,
        syndrome: u8,
        partial: bool,
    ) {
        let m = &mut self.monitors[index];
        if partial {
            if matches!(error, RamError::Double) {
                m.sr |= 4;
            }
            return;
        }
        // MxCR.ECCELEN controls capture, independently of IRQ enables.
        if m.cr & 32 != 0 && m.sr == 0 {
            m.far = word;
            m.data = data;
            m.syndrome = syndrome;
        }
        m.sr |= match error {
            RamError::Single => 1,
            RamError::Double => 2,
        };
    }
    pub fn irq(&self) -> bool {
        // §3.4.1 GIE gates only the global selections.
        let global = if self.ier & 1 != 0 { self.ier >> 1 } else { 0 };
        self.monitors
            .iter()
            .any(|m| m.sr & (global | m.cr >> 2) != 0)
    }
    pub fn valid(&self, count: usize) -> bool {
        self.ier <= 15
            && self.monitors.iter().enumerate().all(|(i, m)| {
                m.cr & !60 == 0
                    && m.sr <= 7
                    && (i < count
                        || (m.cr | m.sr | m.far | m.data[0] | m.data[1] | u32::from(m.syndrome))
                            == 0)
            })
    }
}

// RM0433 §2.4 specifies SECDED and the check widths, but not the parity matrix.
// Distinct odd-weight columns make any pair of errors an even nonzero syndrome.
// Unit columns belong to the check bits.
fn columns() -> impl Iterator<Item = u8> {
    (1u8..=255).filter(|x| x.count_ones() > 1 && x.count_ones() % 2 == 1)
}

pub fn encode(data: u64) -> u8 {
    columns()
        .take(64)
        .enumerate()
        .fold(0, |code, (bit, column)| {
            if data & (1 << bit) != 0 {
                code ^ column
            } else {
                code
            }
        })
}

pub fn decode(data: u64, check: u8) -> (u64, u8, Option<RamError>) {
    let syndrome = encode(data) ^ check;
    if syndrome == 0 {
        return (data, 0, None);
    }
    if syndrome.count_ones() % 2 == 0 {
        return (data, syndrome, Some(RamError::Double));
    }
    let correction = columns()
        .take(64)
        .position(|x| x == syndrome)
        .map_or(0, |bit| 1u64 << bit);
    (data ^ correction, syndrome, Some(RamError::Single))
}

#[test]
fn secded_all_bit_pairs() {
    for bits in [32, 64] {
        let data = if bits == 32 {
            0xabcdef
        } else {
            0xabcdef0123456789
        };
        let check = encode(data);
        let n = bits + if bits == 32 { 7 } else { 8 };
        let flip = |bit| {
            if bit < bits {
                (1u64 << bit, 0)
            } else {
                (0, 1u8 << (bit - bits))
            }
        };
        for i in 0..n {
            let (d, c) = flip(i);
            let (fixed, _, error) = decode(data ^ d, check ^ c);
            assert_eq!(fixed, data);
            assert!(matches!(error, Some(RamError::Single)));
            for j in 0..i {
                let (e, f) = flip(j);
                assert!(matches!(
                    decode(data ^ d ^ e, check ^ c ^ f).2,
                    Some(RamError::Double)
                ));
            }
        }
    }
}
