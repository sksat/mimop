use super::{PRESCALER_2, Timer8};

const CPU: u32 = 16_000_000;
const BUSY: [u8; 5] = [2, 1, 16, 8, 4];

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Tosc {
    crystal: bool,
    external: u32,
    control: u8,
    phase: u32,
    cpu: Option<u32>,
    buffer: [u8; 5],
    busy: u8,
    first: u8,
    pending: u8,
    syncing: u8,
    delay: u8,
    sleeping: bool,
    frozen_count: Option<u8>,
    wake_flags: u8,
    blocked: u8,
}

impl Tosc {
    pub(super) fn reset(&mut self) {
        *self = Self {
            crystal: self.crystal,
            external: self.external,
            ..Default::default()
        };
    }
    fn hz(&self) -> u32 {
        let raw = self.source();
        if raw >= self.cpu.unwrap_or(CPU) / 4 {
            0
        } else {
            raw
        }
    }
    fn source(&self) -> u32 {
        if self.control & 64 != 0 {
            self.external
        } else if self.crystal {
            32768
        } else {
            0
        }
    }
    pub(super) fn next(&self) -> u64 {
        let mut n = if self.delay == 0 {
            u64::MAX
        } else {
            self.delay as u64
        };
        if self.hz() != 0 {
            n = n.min((self.cpu.unwrap_or(CPU) - self.phase).div_ceil(self.hz()) as u64);
        }
        n
    }
    pub(super) fn valid(&self) -> bool {
        self.phase < self.cpu.unwrap_or(CPU) && self.external < CPU / 4 && self.delay <= 3
    }
}

impl Timer8 {
    pub(crate) fn set_clock(&mut self, hz: u32) {
        if self.tosc.is_none() && hz == CPU {
            return;
        }
        let t = self.tosc.get_or_insert_default();
        t.phase = (u64::from(t.phase) * u64::from(hz) / u64::from(t.cpu.unwrap_or(CPU))) as u32;
        t.cpu = Some(hz);
        if t.control & 32 != 0 && t.source() != 0 && t.hz() == 0 {
            eprintln!("warning: Timer2 stopped, TOSC must be below clkIO/4");
        }
    }

    pub(crate) fn sleep_async(&mut self, power_save: bool) {
        let Some(t) = self.tosc.as_mut().filter(|t| t.control & 32 != 0) else {
            return;
        };
        t.sleeping = true;
        if power_save {
            t.frozen_count.get_or_insert(self.tcnt);
        }
        self.tifr |= t.wake_flags;
        if t.busy != 0 {
            eprintln!("warning: entering sleep with pending Timer2 writes");
            if t.busy & 24 != 0 {
                t.blocked |= 2;
            }
            if t.busy & 20 != 0 {
                t.blocked |= 4;
            }
        }
    }
    pub(crate) fn resume_async(&mut self) {
        if let Some(t) = self.tosc.as_mut() {
            t.sleeping = false;
            t.blocked = 0;
        }
    }

    pub fn connect_crystal(&mut self) {
        self.tosc.get_or_insert_default().crystal = true;
    }
    pub fn connect_external_clock(&mut self, hz: u32) -> Result<(), String> {
        if !(1..CPU / 4).contains(&hz) {
            return Err("Timer2 external clock must be 1..3999999 Hz".into());
        }
        self.tosc.get_or_insert_default().external = hz;
        Ok(())
    }
    pub(crate) fn asynchronous(&self) -> bool {
        self.tosc.as_ref().is_some_and(|t| t.control & 32 != 0)
    }
    pub(super) fn async_read(&self, addr: u32) -> Option<u8> {
        let t = self.tosc.as_ref()?;
        match addr {
            0xb2 => t.frozen_count,
            0xb6 => Some(t.control | t.busy),
            0xb0 | 0xb1 | 0xb3 | 0xb4 if t.busy & BUSY[(addr - 0xb0) as usize] != 0 => {
                Some(t.buffer[(addr - 0xb0) as usize] & if addr == 0xb1 { 15 } else { 255 })
            }
            _ => None,
        }
    }
    pub(super) fn async_write(&mut self, addr: u32, v: u8) -> bool {
        if addr == 0x43 {
            self.gtccr = v & if v & 128 != 0 { 0x83 } else { 2 };
            if v & 2 != 0 && !self.asynchronous() {
                self.prescaler_count = 0;
                if v & 128 == 0 {
                    self.gtccr = 0;
                }
            }
            return true;
        }
        if addr == 0xb6 {
            let t = self.tosc.get_or_insert_default();
            if t.control != v & 0x60 {
                if t.control & 32 != 0 && (t.control ^ v) & 64 != 0 {
                    eprintln!("warning: change EXCLK before setting AS2");
                }
                **t = Tosc {
                    control: v & 0x60,
                    crystal: t.crystal,
                    external: t.external,
                    cpu: t.cpu,
                    ..Default::default()
                };
                if v & 32 != 0 && t.hz() == 0 {
                    eprintln!(
                        "warning: Timer2 stopped: ASSR.AS2 requires {} on TOSC1",
                        if v & 64 == 0 {
                            "a crystal (--timer2-clock crystal)"
                        } else {
                            "an external clock (--timer2-clock HZ)"
                        }
                    );
                }
            }
            return true;
        }
        if (0xb0..=0xb4).contains(&addr) && self.asynchronous() {
            let t = self.tosc.as_mut().unwrap();
            let i = (addr - 0xb0) as usize;
            if t.busy & BUSY[i] != 0 {
                eprintln!("warning: ignored Timer2 write to busy register {addr:#x}");
            } else {
                t.busy |= BUSY[i];
                t.first |= BUSY[i];
                t.buffer[i] = v;
            }
            return true;
        }
        false
    }
    #[cold]
    pub(super) fn advance_async(&mut self, mut n: u64) -> bool {
        let mut t = self.tosc.take().unwrap();
        let mut counted = false;
        while n != 0 {
            let step = n.min(t.next());
            n -= step;
            if t.delay != 0 {
                t.delay -= step as u8;
                if t.delay == 0 {
                    if t.sleeping {
                        t.wake_flags = t.syncing;
                    }
                    self.tifr |= std::mem::take(&mut t.syncing);
                }
            }
            if t.hz() == 0 {
                break;
            }
            t.phase += step as u32 * t.hz();
            if t.phase < t.cpu.unwrap_or(CPU) {
                continue;
            }
            t.phase -= t.cpu.unwrap_or(CPU);
            t.wake_flags = 0;
            if !t.sleeping {
                t.frozen_count = None;
            }
            if self.gtccr & 2 != 0 {
                self.prescaler_count = 0;
                if self.gtccr & 128 == 0 {
                    self.gtccr = 0;
                }
            } else {
                self.prescaler_count = self.prescaler_count.wrapping_add(1);
                let divisor = PRESCALER_2[(self.tccrb & 7) as usize];
                if divisor != 0 && self.prescaler_count.is_multiple_of(divisor) {
                    counted = true;
                    if self.osc_erratum && !self.warned_osc && t.control & 64 == 0 {
                        eprintln!(
                            "warning: ATMEGA328P-OSC32K: asynchronous Timer2 is inaccurate, using nominal 32768 Hz"
                        );
                        self.warned_osc = true;
                    }
                    // Synchronize flags independently of the CPU's write-one-to-clear register.
                    t.syncing = std::mem::take(&mut t.pending);
                    if t.syncing != 0 {
                        t.delay = 3;
                    }
                    let old = std::mem::take(&mut self.tifr);
                    self.count(1);
                    t.pending = self.tifr & !t.blocked;
                    self.tifr = old;
                    if t.busy & 24 != 0 {
                        t.pending &= !2;
                    }
                    if t.busy & 20 != 0 {
                        t.pending &= !4;
                    }
                }
            }
            let latch = t.busy & !t.first;
            t.busy = t.first;
            t.first = 0;
            for (i, mask) in BUSY.into_iter().enumerate() {
                if latch & mask != 0 {
                    self.io_write(super::TimerBase::Timer2, 0xb0 + i as u32, t.buffer[i]);
                }
            }
        }
        self.tosc = Some(t);
        counted
    }
}
