//! ATmega328P self-programming (DS40002061B §27).
use crate::system::clock::ProgrammingClock;

// SPMCSR command encodings (§27.9.1), including SPMEN.
const LOAD: u8 = 0x01;
const ERASE: u8 = 0x03;
const WRITE: u8 = 0x05;
const BLBSET: u8 = 0x09;
const RWWSRE: u8 = 0x11;
const SIGRD: u8 = 0x21;
const SPMIE: u8 = 0x80;
const BLB01: u8 = 1 << 2;
const BLB02: u8 = 1 << 3;
const BLB11: u8 = 1 << 4;
const BLB12: u8 = 1 << 5;

const PROGRAM_CYCLES: u64 = 72_000;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
struct Page(#[serde(with = "mimop::state::array")] [u8; 128]);
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
enum Operation {
    Erase(u16),
    Write(u16, Box<Page>),
    Lock(u8),
}

pub const NRWW: u32 = 0x3800;
/// The calibration byte of the RC oscillator in the signature row.
/// It gives 8 MHz on the typical curve, which `clock::rc_hz` follows.
pub(crate) const OSCCAL_CALIBRATION: u8 = 178;
fn page(z: u16) -> usize {
    usize::from(z & 0x7f80)
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fuses {
    pub low: u8,
    pub high: u8,
    pub extended: u8,
    pub lock: u8,
}
impl Default for Fuses {
    fn default() -> Self {
        Self {
            low: 0xff,
            high: 0xdf,
            extended: 0xfd,
            lock: 0xff,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct AvrFlashController {
    pub fuses: Fuses,
    command: u8,
    mcucr: u8,
    iv_deadline: u64,
    deadline: u64,
    timing: ProgrammingClock,
    #[serde(with = "mimop::state::array")]
    buffer: [u8; 128],
    loaded: u64,
    pending: Option<Operation>,
    rww_blocked: bool,
}
impl Default for AvrFlashController {
    fn default() -> Self {
        Self {
            fuses: Fuses::default(),
            command: 0,
            mcucr: 0,
            iv_deadline: 0,
            deadline: u64::MAX,
            timing: ProgrammingClock::default(),
            buffer: [255; 128],
            loaded: 0,
            pending: None,
            rww_blocked: false,
        }
    }
}
impl AvrFlashController {
    pub(crate) fn valid_at(&self, now: u64) -> bool {
        let cmd = self.command & 63;
        let valid_command = match self.pending {
            Some(Operation::Erase(_)) => cmd == ERASE,
            Some(Operation::Write(..)) => cmd == WRITE,
            Some(Operation::Lock(_)) => cmd == BLBSET,
            None => !self.enabled() || self.deadline.saturating_sub(now) <= 4,
        };
        valid_command
            && self.timing.valid()
            && if self.enabled() {
                self.deadline > now
                    && self.deadline - now
                        <= self
                            .timing
                            .rescale(PROGRAM_CYCLES, ProgrammingClock::default())
            } else {
                self.deadline == u64::MAX
            }
    }
    pub fn reset_pc(&self) -> u32 {
        if self.fuses.high & 1 == 0 {
            self.boot_start()
        } else {
            0
        }
    }
    pub(crate) fn retime(&mut self, now: u64, timing: ProgrammingClock) {
        let old = std::mem::replace(&mut self.timing, timing);
        if self.pending.is_some() {
            self.deadline = now + timing.rescale(self.deadline.saturating_sub(now), old);
        }
    }
    pub fn reset(&mut self) {
        // §27.8.11: assume adequate supply to finish an in-flight operation.
        self.clear_buffer();
        self.iv_deadline = 0;
        self.mcucr = 0;
        self.command &= 63;
        if self.pending.is_none() {
            self.command = 0;
            self.deadline = u64::MAX;
            self.rww_blocked = false;
        }
    }
    // §12: the second write may finish on the fourth clock.
    pub fn mcucr(&self, now: u64) -> u8 {
        self.mcucr | u8::from(now < self.iv_deadline)
    }
    pub fn write_mcucr(&mut self, value: u8, now: u64) -> bool {
        self.mcucr = (self.mcucr & 2) | (value & 0x10);
        if value & 1 != 0 {
            self.iv_deadline = now.saturating_add(4);
        } else if self.iv_deadline != 0 && now <= self.iv_deadline {
            self.mcucr = value & 0x12;
            self.iv_deadline = 0;
            return true;
        }
        false
    }
    pub fn vector_base(&self) -> u32 {
        if self.mcucr & 2 != 0 {
            self.boot_start()
        } else {
            0
        }
    }
    pub fn irq_masked(&self, pc: u32, now: u64) -> bool {
        if now < self.iv_deadline {
            return true;
        }
        let boot = pc >= self.boot_start();
        boot != (self.mcucr & 2 != 0) && self.fuses.lock & if boot { BLB12 } else { BLB02 } == 0
    }
    // Table 27-13 uses word addresses.
    pub fn boot_start(&self) -> u32 {
        0x4000 - (0x800 >> ((self.fuses.high >> 1) & 3))
    }
    pub fn clear_buffer(&mut self) {
        self.loaded = 0;
        self.buffer.fill(255);
    }
    fn load(&mut self, z: u16, data: u16) -> Result<(), &'static str> {
        let i = usize::from(z & 0x7e);
        let bit = 1u64 << (i / 2);
        if self.loaded & bit != 0 {
            return Err("SPM page buffer word already loaded");
        }
        self.loaded |= bit;
        self.buffer[i..i + 2].copy_from_slice(&data.to_le_bytes());
        Ok(())
    }
    // §27.9.1. Tick denotes the boundary just before the next CPU cycle.
    pub fn arm(&mut self, value: u8, now: u64) {
        if self.pending.is_some() {
            self.command = (value & SPMIE) | (self.command & 63);
            return;
        }
        // §27.8.2 aborts a partial load on the register write itself.
        if value & 0x10 != 0 {
            self.clear_buffer();
        }
        self.command = value & if value & 1 != 0 { 0xbf } else { SPMIE };
        self.deadline = if value & 1 != 0 {
            now.saturating_add(if value & 0x3f == SIGRD { 3 } else { 4 })
        } else {
            u64::MAX
        };
    }
    pub fn csr(&self) -> u8 {
        self.command | if self.rww_blocked { 64 } else { 0 }
    }
    fn special_read(&self, now: u64) -> bool {
        self.pending.is_none()
            && match self.command & 0x3f {
                SIGRD => now < self.deadline,
                // BLBSET still accepts SPM on cycle four (§27.8.9).
                BLBSET => now.saturating_add(1) < self.deadline,
                _ => false,
            }
    }
    pub fn pending_irq(&self) -> bool {
        self.command & 0x81 == 0x80
    }
    /// An operation runs, or RWWSB still blocks the RWW section.
    #[inline]
    pub fn busy(&self) -> bool {
        self.rww_blocked || self.pending.is_some()
    }
    pub fn rww_blocked(&self) -> bool {
        self.rww_blocked
    }
    #[inline]
    pub fn stalled(&self) -> bool {
        match self.pending {
            Some(Operation::Erase(z) | Operation::Write(z, _)) => page(z) >= NRWW as usize * 2,
            _ => false,
        }
    }
    #[inline]
    pub fn advance(&mut self, now: u64, flash: &mut [u8]) {
        if now >= self.deadline {
            match self.pending.take() {
                Some(Operation::Erase(z)) => flash[page(z)..page(z) + 128].fill(255),
                Some(Operation::Write(z, data)) => {
                    for (cell, byte) in flash[page(z)..page(z) + 128].iter_mut().zip(data.0.iter())
                    {
                        *cell &= *byte;
                    }
                }
                Some(Operation::Lock(value)) => self.fuses.lock &= value | 0xc0,
                None => {}
            }
            self.command &= SPMIE;
            self.deadline = u64::MAX;
        }
    }
    pub fn next_event_in(&self, now: u64) -> u64 {
        if self.rww_blocked || self.stalled() {
            return 0;
        }
        if now < self.iv_deadline {
            return 0;
        }
        self.deadline.saturating_sub(now)
    }
    pub fn enabled(&self) -> bool {
        self.command & 1 != 0
    }

    // §§27.5, 27.8.9–10. General LB bits only constrain external programming.
    pub fn lpm(&mut self, pc: u32, z: u16, now: u64, flash: &[u8]) -> Result<u8, &'static str> {
        if self.special_read(now) {
            let signature = self.command & 32 != 0;
            self.arm(self.command & SPMIE, now);
            return if signature {
                match z {
                    0 => Ok(0x1e),
                    1 => Ok(OSCCAL_CALIBRATION),
                    2 => Ok(0x95),
                    4 => Ok(0x0f),
                    _ => Err("reserved signature address"),
                }
            } else {
                match z {
                    0 => Ok(self.fuses.low),
                    1 => Ok(self.fuses.lock),
                    2 => Ok(self.fuses.extended),
                    3 => Ok(self.fuses.high),
                    _ => Err("reserved fuse address"),
                }
            };
        }
        if self.rww_blocked && u32::from(z / 2) < NRWW {
            return Err("LPM from RWW while RWWSB set");
        }
        let target = u32::from(z / 2) >= self.boot_start();
        if target != (pc >= self.boot_start())
            && self.fuses.lock & if target { BLB12 } else { BLB02 } == 0
        {
            return Err("LPM denied by boot lock bits");
        }
        Ok(flash.get(z as usize).copied().unwrap_or(0))
    }

    pub fn spm(&mut self, pc: u32, z: u16, data: u16, now: u64) -> Result<(), &'static str> {
        if pc < self.boot_start() {
            return Ok(());
        }
        if self.pending.is_some() {
            return Err("SPM while programming");
        }
        let cmd = self.command & 0x3f;
        let write_bit = if page(z) >= self.boot_start() as usize * 2 {
            BLB11
        } else {
            BLB01
        };
        if matches!(cmd, ERASE | WRITE) && self.fuses.lock & write_bit == 0 {
            return Err("SPM denied by boot lock bits");
        }
        match cmd {
            0 | SIGRD => return Ok(()),
            LOAD => {
                self.load(z, data)?;
                self.rww_blocked = false;
            }
            RWWSRE => {
                self.rww_blocked = false;
            }
            ERASE | WRITE | BLBSET => {
                if cmd != BLBSET && page(z) < NRWW as usize * 2 {
                    self.rww_blocked = true;
                }
                self.pending = Some(match cmd {
                    ERASE => Operation::Erase(z),
                    WRITE => {
                        let data = Box::new(Page(self.buffer));
                        self.clear_buffer();
                        Operation::Write(z, data)
                    }
                    _ => Operation::Lock(data as u8),
                });
                let cycles = self
                    .timing
                    .rescale(PROGRAM_CYCLES, ProgrammingClock::default());
                self.deadline = now.saturating_add(cycles);
                return Ok(());
            }
            // Any other combination has no effect (section 27.9.1).
            _ => {}
        }
        self.arm(self.command & SPMIE, now);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        let mut c = AvrFlashController::default();
        for (bits, start) in [0x3800, 0x3c00, 0x3e00, 0x3f00].into_iter().enumerate() {
            c.fuses.high = (bits as u8) << 1;
            assert_eq!(c.boot_start(), start);
            assert_eq!(NRWW, 0x3800);
        }
        c.arm(9, 10);
        assert!(c.special_read(12));
        assert!(!c.special_read(13));
        c.advance(13, &mut []);
        assert_eq!(c.csr(), 9);
        c.advance(14, &mut []);
        assert_eq!(c.csr(), 0);
    }
    #[test]
    fn buffer_aliases_and_clear() {
        let mut c = AvrFlashController::default();
        c.load(0xfffe, 0x1234).unwrap();
        assert_eq!(page(0xfffe), 0x7f80);
        assert_eq!(&c.buffer[126..], &[0x34, 0x12]);
        assert!(c.load(0x7f, 0).is_err());
        c.clear_buffer();
        assert_eq!(c.buffer, [255; 128]);
        c.load(0x7e, 0).unwrap();
    }
}
