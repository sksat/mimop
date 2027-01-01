//! RP2350 §3.7.4.11 and Arm DDI0553 B14.2. The comparator bank is private to each MEM-AP.
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Dwt {
    control: u32,
    cycles: u32,
    sleep: u8,
    exception: u8,
    comp: [u32; 4],
    function: [u32; 4],
    matched: Cell<u8>,
    pub events: u8,
}

impl Dwt {
    pub fn read(&self, a: u32) -> u32 {
        let i = ((a.wrapping_sub(0x20) >> 4) & 3) as usize;
        match a {
            0 => 4 << 28 | self.control,
            4 => self.cycles,
            12 => self.exception.into(),
            16 => self.sleep.into(),
            0x20..=0x58 if a & 15 == 0 => self.comp[i],
            0x20..=0x58 if a & 15 == 8 => {
                let hit = self.matched.get();
                self.matched.set(hit & !(1 << i));
                [11, 17, 10, 4][i] << 27 | self.function[i] | u32::from(hit >> i & 1) << 24
            }
            _ => 0,
        }
    }
    pub fn write(&mut self, a: u32, v: u32) {
        let i = ((a.wrapping_sub(0x20) >> 4) & 3) as usize;
        match a {
            0 => {
                self.control = v & 0x8c0001;
                if v & 0xffffff & !self.control != 0 {
                    eprintln!("warning: unsupported DWT profiling or trace control {v:#x}")
                }
            }
            4 => self.cycles = v,
            12 => self.exception = v as u8,
            16 => self.sleep = v as u8,
            0x20..=0x58 if a & 15 == 0 => self.comp[i] = v,
            0x20..=0x58 if a & 15 == 8 => {
                let valid = match v & 15 {
                    0 | 2 | 4..=6 => true,
                    1 => i == 0,
                    3 | 7 => i % 2 == 1,
                    8..=10 => i == 3,
                    _ => false,
                };
                if !valid || v & 0x30 > 0x10 || v & 0xc00 == 0xc00 {
                    eprintln!("warning: unsupported DWT_FUNCTION{i} {v:#x}");
                    self.function[i] = 0;
                } else {
                    self.function[i] = v & 0xc3f
                }
            }
            _ => eprintln!("warning: unsupported DWT write at offset {a:#x}"),
        }
    }
    pub fn armed(&self) -> bool {
        self.function.iter().any(|v| v & 15 != 0)
    }
    pub fn tick(&mut self, sleep: bool, exception: bool) {
        if self.control & 0x800001 == 1 {
            self.cycles = self.cycles.wrapping_add(1)
        }
        if sleep && self.control & 0x80000 != 0 {
            self.sleep = self.sleep.wrapping_add(1)
        }
        if exception && self.control & 0x40000 != 0 {
            self.exception = self.exception.wrapping_add(1)
        }
    }
    pub fn check(&mut self, pc: u32, access: Option<(u32, u32, bool)>, value: Option<u32>) -> bool {
        self.events = 0;
        let mut halt = false;
        for (i, &f) in self.function.iter().enumerate() {
            let mode = f & 15;
            let base = self.comp[i];
            let size = 1 << (f >> 10);
            let limit =
                if i % 2 == 0 && matches!((mode, self.function[i + 1] & 15), (2, 3) | (4..=6, 7)) {
                    self.comp[i + 1]
                } else {
                    base | (size - 1)
                };
            let hit = match mode {
                1 => self.cycles == base,
                2 => (base..=limit).contains(&pc),
                4..=6 | 8..=10 => access.is_some_and(|(a, n, w)| {
                    if mode & 3 == 1 && !w || mode & 3 == 2 && w {
                        return false;
                    }
                    if mode < 8 {
                        return a <= limit && a.saturating_add(n.saturating_sub(1)) >= base;
                    }
                    value.is_some_and(|v| {
                        let mask = u32::MAX >> (32 - size * 8);
                        (0..n.min(4)).any(|j| {
                            j + size <= n
                                && a.wrapping_add(j).is_multiple_of(size)
                                && (v >> (j * 8)) & mask == base & mask
                        })
                    })
                }),
                _ => false,
            };
            if hit {
                self.events |= 1 << (i + 1);
                self.matched.set(self.matched.get() | 1 << i);
                halt |= f & 16 != 0;
            }
        }
        halt
    }
}

// RP2350 §3.7.4.11 and tables 149–151. Count simulated cycles, including wrap.
#[test]
fn counters() {
    let mut d = Dwt::default();
    d.write(0, 0xc0001);
    d.write(12, 255);
    d.write(16, 255);
    d.tick(true, false);
    assert_eq!(d.read(16), 0);
    assert_eq!(d.read(12), 255);
    d.write(0, 0x8c0001);
    d.tick(false, true);
    assert_eq!(d.read(12), 0);
    assert_eq!(d.read(4), 1);
}
