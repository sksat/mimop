use crate::{Chip, clock::Clock};
use mimop_core::{
    bus::{AccessWidth, BusAccessor, BusError},
    time::Tick,
};
use mimop_nrf_ip::{Events, gpio::Port, rtc::Rtc};
use mimop_stm32_mainline::{
    bus::{MainlineBus, PollBus},
    elf::ElfTarget,
    nvic::Nvic,
};
use serde::{Deserialize, Serialize};

pub const RAM: u32 = 0x2000_0000;
pub const SIZE: u32 = 256 * 1024;
const CLOCK_POWER: u32 = 0x4000_0000;
const GPIOTE: u32 = 0x4000_6000;
const RTC: [u32; 3] = [0x4000_b000, 0x4001_1000, 0x4002_4000];
const P0: u32 = 0x5000_0000;
const P1: u32 = P0 + 0x300;
const FICR_TEMP_A0: u32 = 0x1000_0404;
const FICR_TEMP_T4: u32 = 0x1000_0444;
const TEMP_A0: u32 = 0x4000_c520;
const TEMP_B0: u32 = 0x4000_c540;
const TEMP_T0: u32 = 0x4000_c560;
const FICR_VARIANT: u32 = 0x1000_0104;
const NVMC_READY: u32 = 0x4001_e400;
const NVMC_CONFIG: u32 = 0x4001_e504;
const UICR_RESET: u32 = 0x1000_1200;
const UICR_NFCPINS: u32 = 0x1000_120c;
const REGOUT0: u32 = 0x1000_1304;
#[derive(Serialize, Deserialize)]
pub struct Bus {
    flash: Vec<u8>,
    pub ram: Vec<u8>,
    uicr: [u32; 5],
    config: u32,
    pub ports: [Port; 2],
    clock: Clock,
    rtc: [Rtc; 3],
    gpiote: Events,
    now: u64,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            flash: vec![255; Self::FLASH_SIZE as usize],
            ram: vec![0; SIZE as usize],
            uicr: [!0; 5],
            config: 0,
            ports: Default::default(),
            clock: Clock::default(),
            rtc: Default::default(),
            gpiote: Events::default(),
            now: 0,
        }
    }
}
impl Bus {
    pub fn reset(&mut self) {
        let mut fresh = Self::default();
        std::mem::swap(&mut fresh.flash, &mut self.flash);
        std::mem::swap(&mut fresh.ram, &mut self.ram);
        fresh.uicr = self.uicr;
        fresh.now = self.now;
        *self = fresh;
    }
    pub fn sample(&self, nvic: &mut Nvic<Chip>) {
        nvic.set_line(0, self.clock.events.irq());
        nvic.set_line(6, self.gpiote.irq());
        for (i, irq) in [11, 17, 36].into_iter().enumerate() {
            nvic.set_line(irq, self.rtc[i].events.irq())
        }
        nvic.repend_held();
    }
    fn access(&mut self, a: u32, w: Option<u32>) -> Option<u32> {
        if !a.is_multiple_of(4) {
            return None;
        }
        let base = a & !4095;
        let o = a - base;
        if let Some(i) = RTC.iter().position(|&b| b == base) {
            return self.rtc[i].access(o, w, if i == 0 { 3 } else { 4 });
        }
        match base {
            CLOCK_POWER => return self.clock.access(self.now, o, w),
            GPIOTE => return self.gpiote.access(o, (o == 0x17c).then_some(31), w),
            P0 => {
                let i = usize::from(a >= P1 + 0x504);
                return self.ports[i].access(a - [P0, P1][i], w, 32 >> i);
            }
            _ => {}
        }
        match a {
            // embassy-nrf 0.11.0 src/lib.rs:883-899 copies anomaly 66 coefficients.
            FICR_TEMP_A0..=FICR_TEMP_T4 if w.is_none() => Some(0),
            _ if w.is_some()
                && [(TEMP_A0, 6), (TEMP_B0, 6), (TEMP_T0, 5)]
                    .iter()
                    .any(|&(base, n)| mimop_nrf_ip::index(a, base, n).is_some()) =>
            {
                Some(0)
            }
            FICR_VARIANT if w.is_none() => Some(u32::from_be_bytes(*b"AAFA")),
            NVMC_READY if w.is_none() => Some(1),
            NVMC_CONFIG => {
                if let Some(v) = w {
                    self.config = v
                }
                Some(self.config)
            }
            UICR_RESET..=UICR_NFCPINS | REGOUT0 => {
                let i = if a == REGOUT0 {
                    4
                } else {
                    ((a - UICR_RESET) / 4) as usize
                };
                if let Some(v) = w {
                    if self.config != 1 {
                        return None;
                    }
                    self.uicr[i] &= v
                }
                Some(self.uicr[i])
            }
            _ => None,
        }
    }
    fn store(&mut self, address: u32, data: &[u8]) -> Result<(), BusError> {
        let i =
            Self::sram_offset(address, data.len() as u32).ok_or(BusError::Unmapped { address })?;
        self.load_sram(i, data);
        Ok(())
    }
}
impl PollBus for Bus {
    type Chip = Chip;
    fn peek(&self, a: u32, width: usize) -> Option<u32> {
        let (memory, i) = if a < RAM {
            (&self.flash, a as usize)
        } else {
            (&self.ram, (a - RAM) as usize)
        };
        let mut bytes = [0; 4];
        bytes
            .get_mut(..width)?
            .copy_from_slice(memory.get(i..i.checked_add(width)?)?);
        Some(u32::from_le_bytes(bytes))
    }
    fn is_poll_register(&self, _: u32, _: AccessWidth) -> bool {
        false
    }
    fn poll_value(&self, _: u32, _: AccessWidth, _: Tick) -> Option<(u32, Tick)> {
        None
    }
    fn next_event(&self) -> Option<Tick> {
        let rtc = self
            .rtc
            .iter()
            .filter(|_| self.clock.active[1])
            .filter_map(Rtc::deadline)
            .map(|d| self.now.saturating_add(d));
        rtc.chain(self.clock.due.into_iter().flatten())
            .min()
            .map(Tick)
    }
}
impl MainlineBus for Bus {
    const FLASH_BASE: u32 = 0;
    const FLASH_SIZE: u32 = 1024 * 1024;
    const SRAM_BASE: u32 = RAM;
    const SRAM_SIZE: u32 = SIZE;
    const FLASH_STORE_MMIO: bool = false;
    const BIT_BAND: bool = false;
    fn set_now(&mut self, t: Tick) {
        if self.clock.active[1] {
            for rtc in &mut self.rtc {
                rtc.advance(t.0 - self.now);
            }
        }
        self.now = t.0;
        self.clock.advance(t.0);
    }
    type ReadMark = ();
    fn read_mark(&self) {}
    fn read_needs_boundary(&self, _: (), _: u32) -> bool {
        false
    }
    fn sram_bank_mut(&mut self, _: usize) -> Option<&mut [u8]> {
        Some(&mut self.ram)
    }
}
impl ElfTarget for Bus {
    fn load_flash(&mut self, i: usize, b: &[u8]) {
        self.flash[i..i + b.len()].copy_from_slice(b)
    }
    fn load_sram(&mut self, i: usize, b: &[u8]) {
        self.ram[i..i + b.len()].copy_from_slice(b)
    }
}
impl BusAccessor<()> for Bus {
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        self.peek(address, 1)
            .map(|v| v as u8)
            .ok_or(BusError::Unmapped { address })
    }
    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.peek(address, 2)
            .map(|v| v as u16)
            .ok_or(BusError::Unmapped { address })
    }
    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        self.peek(address, 4)
            .or_else(|| self.access(address, None))
            .ok_or(BusError::Unmapped { address })
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.store(a, &[v])
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.store(a, &v.to_le_bytes())
    }
    fn write32(&mut self, _: &(), address: u32, v: u32) -> Result<(), BusError> {
        if Self::sram_offset(address, 4).is_some() {
            return self.store(address, &v.to_le_bytes());
        }
        self.access(address, Some(v))
            .map(|_| ())
            .ok_or(BusError::Unmapped { address })
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        self.peek(a, 2).map(|v| v as u16)
    }
}
