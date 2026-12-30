const CFGLR: u32 = 0;
const CFGHR: u32 = 4;
const INDR: u32 = 8;
const OUTDR: u32 = 12;
const BSHR: u32 = 16;
const BCR: u32 = 20;
const CFGXR: u32 = 28;
const BSXR: u32 = 32;
const MODE: u32 = 3;
const CNF_AF: u32 = 8;
const INPUT_FLOATING: u32 = 4;
const INPUT_PULL: u32 = 8;
const PAD_MASK: u32 = 0xffffff;
const FLOATING_RESET: u32 = 0x44444444;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Port {
    cfg: [u32; 3],
    out: u32,
}

impl Default for Port {
    fn default() -> Self {
        Self {
            cfg: [FLOATING_RESET; 3],
            out: 0,
        }
    }
}

impl Port {
    pub(super) fn mode(&self, i: usize) -> u32 {
        (self.cfg[i / 8] >> (4 * (i % 8))) & 15
    }

    pub(super) fn af_output(&self, i: usize) -> bool {
        self.mode(i) & CNF_AF != 0 && self.mode(i) & MODE != 0
    }

    pub(super) fn input(&self, i: usize) -> bool {
        matches!(self.mode(i), INPUT_FLOATING | INPUT_PULL)
    }

    pub(super) fn pads(&self) -> u32 {
        let mut pins = 0;
        for i in 0..24 {
            let mode = self.mode(i);
            if mode & MODE != 0 && mode & CNF_AF == 0 || mode == INPUT_PULL {
                pins |= self.out & (1 << i)
            }
        }
        pins
    }

    pub(super) fn access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        match a {
            CFGLR | CFGHR | CFGXR => {
                let i = if a == CFGXR { 2 } else { a as usize / 4 };
                if w.is_some() {
                    self.cfg[i] = v
                }
                Ok(self.cfg[i])
            }
            INDR if w.is_none() => Ok(self.pads()),
            OUTDR => {
                if w.is_some() {
                    self.out = v & PAD_MASK
                }
                Ok(self.out)
            }
            BSHR | BSXR if w.is_some() => {
                let shift = if a == BSXR { 16 } else { 0 };
                self.out = ((self.out & !((v >> 16) << shift)) | ((v & 65535) << shift)) & PAD_MASK;
                Ok(0)
            }
            BCR if w.is_some() => {
                self.out &= !v;
                Ok(0)
            }
            _ => Err(format!("unsupported GPIO +{a:#x}")),
        }
    }
}
