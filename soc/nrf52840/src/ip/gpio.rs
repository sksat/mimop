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
const PULL: u32 = 3 << 2;
const PULL_UP: u32 = 3 << 2;
const DRIVE: u32 = 7 << 8;
const SENSE: u32 = 3 << 16;
const SENSE_HIGH: u32 = 2 << 16;
const SENSE_LOW: u32 = 3 << 16;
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
    pub fn clearing_latch(&self, offset: u32, value: u32) -> bool {
        self.latched && offset == LATCH && value != 0
    }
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
                    self.cnf[i] = config & (INPUT_DISCONNECT | PULL | DRIVE | SENSE);
                    self.dir = (self.dir & !(1 << i)) | ((config & 1) << i)
                }
                Some(self.cnf[i] | ((self.dir >> i) & 1))
            }
        }
    }
}

impl Port {
    pub fn resolve(
        &mut self,
        dir: u32,
        out: u32,
        drive: u32,
        levels: u32,
        pullups: u32,
    ) -> (u32, bool) {
        let (mut pads, mut sense) = (0, 0);
        self.input = 0;
        for (i, &c) in self.cnf.iter().enumerate() {
            let bit = 1 << i;
            let high = out & bit != 0;
            let open = matches!(((c >> 8) & 7, high), (4 | 5, false) | (6 | 7, true));
            let level = if dir & bit != 0 && !open {
                high
            } else if drive & bit != 0 {
                levels & bit != 0
            } else {
                pullups & bit != 0 || c & PULL == PULL_UP
            };
            if level {
                pads |= bit
            }
            if c & INPUT_DISCONNECT == 0 {
                if level {
                    self.input |= bit
                }
                if c & SENSE == if level { SENSE_HIGH } else { SENSE_LOW } {
                    sense |= bit
                }
            }
        }
        self.latch |= sense;
        (
            pads,
            if self.latched {
                self.latch != 0
            } else {
                sense != 0
            },
        )
    }
}
