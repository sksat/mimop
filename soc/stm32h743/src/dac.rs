//! RM0433 §26. Software transfers complete at the register write.
use serde::{Deserialize, Serialize};

pub(crate) const GATE: (u32, u32) = (crate::rcc::registers::APB1LENR, 29);
const EN: u32 = 1;
const TEN: u32 = 2;
const TSEL: u32 = 0x3c;
const MODE: u32 = 7;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Dac {
    cr: u32,
    mcr: u32,
    dhr: [u32; 2],
    dor: [u32; 2],
}

// §26.4.4 Each format views the same 12 holding bits.
fn fields(offset: u32) -> impl Iterator<Item = (usize, u32, u32, u32)> {
    let group = (offset - 8) / 12;
    let (width, shift, lsb, mask) = match (offset - 8) % 12 {
        0 => (16, 0, 0, 4095),
        4 => (16, 4, 0, 4095),
        _ => (8, 0, 4, 255),
    };
    (0..2)
        .filter(move |&i| group == 2 || group == i)
        .map(move |i| {
            let pos = shift + if group == 2 { i * width } else { 0 };
            (i as usize, pos, lsb, mask)
        })
}

fn check_cr(v: u32) -> Result<(), &'static str> {
    for c in [v, v >> 16] {
        if c & 0x4000 != 0 {
            return Err("DAC calibration");
        }
        if c & 0x3000 != 0 {
            return Err("DAC DMA");
        }
        if c & 0xc0 != 0 {
            return Err("DAC wave generation");
        }
        // §26.4.2 Table 229. TSEL=0 is software.
        if c & TEN != 0 {
            match (c & TSEL) >> 2 {
                0 => {}
                1..=12 => return Err("DAC timer trigger"),
                13 => return Err("DAC EXTI trigger"),
                _ => return Err("DAC reserved trigger"),
            }
        }
    }
    Ok(())
}

impl Dac {
    pub(crate) fn valid(&self) -> bool {
        self.cr & 0x80008000 == 0
            && check_cr(self.cr).is_ok()
            && self.mcr & !0x30003 == 0
            && self.dhr.iter().chain(&self.dor).all(|v| *v <= 4095)
    }
    pub(crate) fn read(&self, offset: u32) -> Result<u32, &'static str> {
        Ok(match offset {
            0 => self.cr,
            4 | 0x34 => 0,
            8..=0x28 => fields(offset).fold(0, |value, (i, pos, lsb, mask)| {
                value | ((self.dhr[i] >> lsb) & mask) << pos
            }),
            0x2c => self.dor[0],
            0x30 => self.dor[1],
            0x38 => return Err("DAC calibration"),
            0x3c => self.mcr,
            _ => return Err("DAC sample-and-hold"),
        })
    }
    pub(crate) fn write(&mut self, offset: u32, mut v: u32) -> Result<(), &'static str> {
        match offset {
            0 => {
                // §26.4.7 TSEL is locked while the channel is enabled.
                for shift in [0, 16] {
                    if self.cr >> shift & EN != 0 {
                        let mask = TSEL << shift;
                        v = (v & !mask) | (self.cr & mask);
                    }
                }
                check_cr(v)?;
                self.cr = v & 0x7fff7fff;
            }
            4 => {
                for i in 0..2 {
                    if v & (1 << i) != 0 && self.cr >> (16 * i) & TEN != 0 {
                        self.dor[i] = self.dhr[i]
                    }
                }
            }
            8..=0x28 => {
                for (i, pos, lsb, mask) in fields(offset) {
                    self.dhr[i] = ((v >> pos) & mask) << lsb;
                    if self.cr >> (16 * i) & TEN == 0 {
                        self.dor[i] = self.dhr[i]
                    }
                }
            }
            0x2c | 0x30 | 0x34 => {}
            0x38 => return Err("DAC calibration"),
            0x3c => {
                // §26.7.16 Each MODE field is locked by its own EN bit.
                if v & 0x40004 != 0 {
                    return Err("DAC sample-and-hold");
                }
                for shift in [0, 16] {
                    if self.cr >> shift & EN == 0 {
                        let mask = MODE << shift;
                        self.mcr = (self.mcr & !mask) | (v & mask);
                    }
                }
            }
            _ => return Err("DAC sample-and-hold"),
        }
        Ok(())
    }
    /// §§26.4.3, 26.4.6, 26.4.11. Voltage in 1/4096 mV at VREF+ = 3.3 V.
    pub(crate) fn output(&self, i: usize, internal: bool) -> Option<u32> {
        let mode = self.mcr >> (16 * i) & MODE;
        let connected = if internal { mode & 1 != 0 } else { mode != 3 };
        (connected && self.cr >> (16 * i) & EN != 0).then(|| self.dor[i] * 3300)
    }
}
