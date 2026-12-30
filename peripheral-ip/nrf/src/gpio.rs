use super::*;
const OUT: u32 = 0x504;
const OUTSET: u32 = 0x508;
const OUTCLR: u32 = 0x50c;
const IN: u32 = 0x510;
const DIR: u32 = 0x514;
const DIRSET: u32 = 0x518;
const DIRCLR: u32 = 0x51c;
const LATCH: u32 = 0x520;
const DETECTMODE: u32 = 0x524;
const PIN_CNF: u32 = 0x700;
const INPUT_DISCONNECT: u32 = 2;
#[derive(Serialize, Deserialize)]
pub struct Port {
    pub out: u32,
    pub dir: u32,
    pub input: u32,
    cnf: [u32; 32],
    latch: u32,
    latched: bool,
}
impl Default for Port {
    fn default() -> Self {
        Self {
            out: 0,
            dir: 0,
            input: 0,
            cnf: [INPUT_DISCONNECT; 32],
            latch: 0,
            latched: false,
        }
    }
}
impl Port {
    pub fn access(&mut self, o: u32, w: Option<u32>, count: usize) -> Option<u32> {
        let mask = u32::MAX >> (32 - count);
        let v = w.unwrap_or(0) & mask;
        match o {
            OUT | OUTSET | OUTCLR => {
                if w.is_some() {
                    match o {
                        OUT => self.out = v,
                        OUTSET => self.out |= v,
                        _ => self.out &= !v,
                    }
                }
                Some(self.out)
            }
            DIR | DIRSET | DIRCLR => {
                if w.is_some() {
                    match o {
                        DIR => self.dir = v,
                        DIRSET => self.dir |= v,
                        _ => self.dir &= !v,
                    }
                }
                Some(self.dir)
            }
            IN if w.is_none() => Some(self.input),
            LATCH => {
                self.latch &= !v;
                Some(self.latch)
            }
            DETECTMODE => {
                if w.is_some() {
                    self.latched = v & 1 != 0
                }
                Some(self.latched.into())
            }
            _ => {
                let i = index(o, PIN_CNF, count)?;
                if let Some(config) = w {
                    self.cnf[i] = config & 0x3070e;
                    self.dir = (self.dir & !(1 << i)) | ((config & 1) << i)
                }
                Some(self.cnf[i] | ((self.dir >> i) & 1))
            }
        }
    }
}
