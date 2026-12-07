//! RP2350 PADS_BANK0 and PADS_QSPI register blocks.

use essiun_rp_common::write_kind::WriteKind;

pub const BANK0_BASE: u32 = 0x4003_8000;
pub const QSPI_BASE: u32 = 0x4004_0000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pads {
    #[serde(with = "essiun_core::state::array")]
    pub bank0: [u32; 51],
    qspi: [u32; 7],
    pub input_read_lo: bool,
    pub input_read_hi: bool,
}

impl Default for Pads {
    fn default() -> Self {
        let mut bank0 = [0x116; 51];
        bank0[0] = 0;
        bank0[49] = 0x5a;
        bank0[50] = 0x5a;
        Self {
            bank0,
            // §5.2.2 removes QSPI pad isolation before image boot.
            qspi: [0, 0x56, 0x56, 0x56, 0x5a, 0x5a, 0x5a],
            input_read_lo: false,
            input_read_hi: false,
        }
    }
}

impl Pads {
    pub fn reset_selected(&mut self, bank0: bool, qspi: bool) {
        let reset = Self::default();
        if bank0 {
            self.bank0 = reset.bank0;
            self.input_read_lo = false;
            self.input_read_hi = false;
        }
        if qspi {
            self.qspi = reset.qspi;
        }
    }
}

impl Pads {
    pub fn read_bank0(&self, off: u32) -> u32 {
        self.bank0.get((off / 4) as usize).copied().unwrap_or(0)
    }

    pub fn write_bank0(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 0xc8 {
            let mask = if off == 0 { 1 } else { 0x1ff };
            let r = &mut self.bank0[(off / 4) as usize];
            *r = kind.apply(*r, val) & mask;
        }
    }

    pub fn read_qspi(&self, off: u32) -> u32 {
        self.qspi.get((off / 4) as usize).copied().unwrap_or(0)
    }

    pub fn write_qspi(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 0x18 {
            let mask = if off == 0 { 1 } else { 0x1ff };
            let r = &mut self.qspi[(off / 4) as usize];
            *r = kind.apply(*r, val) & mask;
        }
    }
}
