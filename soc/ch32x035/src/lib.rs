//! CH32X035 emulator with direct ELF loading.
mod elf;
mod pads;
mod state;
pub use pads::*;
mod mmio;
pub use mimop::lenient_mmio::{LenientMmioWarning, MmioPolicy};
mod fabric;
#[cfg(test)]
mod tests;
mod timer;
use fabric::Fabric;
use mimop_riscv::qingke_v4::{Hart, RepeatDetector};
#[derive(serde::Serialize, serde::Deserialize, Clone, Default, Debug, PartialEq, Eq)]
/// CH32X035 with a single V4C hart.
pub struct System {
    /// Processor and interrupt controller.
    pub hart: Hart,
    bus: Fabric,
    /// Virtual time in 48 MHz ticks.
    pub now: u64,
    entry: u32,
    next_cpu: u64,
    waking_until: Option<u64>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
/// In-memory checkpoint including peripheral deadlines.
pub struct Snapshot(System);
impl System {
    /// Choose how unsupported peripheral accesses are handled.
    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        self.bus.fallback.policy = policy
    }

    /// Acknowledge a pending SDI print packet as an attached debugger.
    pub fn take_sdi(&mut self) -> Option<Vec<u8>> {
        let [first, last] = self.bus.sdi;
        let n = first as u8;
        if !(1..=7).contains(&n) {
            return None;
        }
        self.bus.sdi[0] = 0;
        Some((first as u64 | (last as u64) << 32).to_le_bytes()[1..=n as usize].to_vec())
    }

    /// Diagnostics collected by lenient MMIO.
    pub fn warnings(&self) -> &[LenientMmioWarning] {
        self.bus.fallback.store.warnings()
    }

    /// Capture a checkpoint at the current virtual time.
    pub fn save(&self) -> Snapshot {
        Snapshot(self.clone())
    }

    /// Resume from a checkpoint.
    pub fn restore(state: Snapshot) -> Self {
        state.0
    }

    /// Whether PC17 TX and PC16 RX are connected, respectively.
    pub fn uart4_route(&self) -> (bool, bool) {
        self.bus.uart4_route()
    }

    /// Process the next CPU boundary and schedule its successor.
    pub fn step_one(&mut self) -> Result<(), String> {
        if self.usb_board().is_some() {
            self.bus.now = self.next_cpu;
            self.clock_usb_board()?;
        }
        self.step_cpu()
    }

    fn step_cpu(&mut self) -> Result<(), String> {
        self.now = self.next_cpu;
        self.bus.now = self.now;
        self.bus.fallback.pc = self.hart.pc;
        if self.hart.deep_sleeping() && self.bus.deep_until() != 0 {
            if self.bus.reset_on_sleep() {
                self.hart.pfic.reset_requested = true;
            }
            if self.hart.idle_until_event() && self.now < self.bus.deep_until() {
                self.next_cpu += self.bus.div();
                self.now = self.next_cpu;
                return Ok(());
            }
            self.bus.due = self.bus.cycles;
        }
        if self.bus.cycles >= self.bus.due {
            self.bus.sync();
            if self.bus.watchdog_event() {
                self.hart = Hart::default();
                self.hart.pc = self.entry;
                self.bus.reset()?;
            }
            self.bus.flash_event();
            self.bus.awu_event();
            if self.bus.peripheral_events()? {
                self.hart = Hart::default();
                self.hart.pc = self.entry;
                self.bus.reset()?;
            }
            self.bus.serial_events()?;
            self.bus.schedule(&mut self.hart.pfic)?
        }
        if self.hart.sleeping() && !self.hart.idle_until_event() && !self.hart.pfic.reset_requested
        {
            let deep = self.hart.deep_sleeping();
            let deadline = *self
                .waking_until
                .get_or_insert_with(|| self.now.saturating_add(if deep { 480 } else { 48 }));
            if self.now < deadline {
                if !deep {
                    self.bus.cycles += 1;
                }
                self.next_cpu += self.bus.div();
                self.now = self.next_cpu;
                return Ok(());
            }
        }
        self.waking_until = None;
        self.execute()
    }

    /// Step the hart when no event is due and it is not in deep sleep.
    #[inline(always)]
    fn execute(&mut self) -> Result<(), String> {
        self.now = self.next_cpu;
        self.bus.now = self.now;
        self.bus.fallback.pc = self.hart.pc;
        self.hart
            .step(&mut self.bus)
            .map_err(|e| format!("tick {} PC {:#x}: {e}", self.now, self.hart.pc))?;
        if self.hart.pfic.reset_requested {
            self.hart = Hart::default();
            self.hart.pc = self.entry;
            self.bus.reset()?;
        }
        if self.bus.dirty {
            self.bus.usb_event()?;
            self.bus.schedule(&mut self.hart.pfic)?
        }
        self.bus.cycles += 1;
        self.next_cpu += self.bus.div();
        self.now = self.next_cpu;
        Ok(())
    }

    /// Execute instructions that no peripheral can observe, before the next event.
    /// Returns whether the last one jumped backward.
    #[inline(always)]
    fn run_quiet(&mut self, end: u64) -> bool {
        let div = self.bus.div();
        // The caller guarantees at least one CPU boundary before end.
        let last_tick = end - 1;
        let budget = (self.bus.due - self.bus.cycles).min(1 + (last_tick - self.next_cpu) / div);
        let (count, last) = self.hart.run_quiet(&mut self.bus, budget);
        if count != 0 {
            self.bus.cycles += count;
            self.next_cpu += count * div;
            self.now = self.next_cpu;
            self.bus.now = self.next_cpu - div;
            self.bus.fallback.pc = last;
        }
        count != 0 && self.hart.pc <= last
    }

    /// Execute CPU boundaries strictly before the given 48 MHz tick.
    pub fn run_until(&mut self, end: u64) -> Result<(), String> {
        if self.usb_board().is_some() {
            return self.run_pair(end);
        }
        self.run_cpu(end)
    }

    #[inline(never)]
    fn run_cpu(&mut self, end: u64) -> Result<(), String> {
        if end < self.now {
            return Err("time reversal".into());
        }
        let mut repeat = RepeatDetector::default();
        while self.next_cpu < end {
            let quiet = self.bus.cycles < self.bus.due && !self.bus.dirty;
            if quiet && self.hart.sleeping() && self.hart.idle_until_event() {
                let div = self.bus.div();
                if self.hart.deep_sleeping() && self.bus.deep_until() != 0 {
                    if self.bus.reset_on_sleep() {
                        self.step_cpu()?;
                        continue;
                    }
                    let until = end.min(self.bus.deep_until());
                    if until > self.next_cpu {
                        self.next_cpu += (until - self.next_cpu).div_ceil(div) * div;
                        self.bus.now = self.next_cpu - div;
                        self.bus.fallback.pc = self.hart.pc;
                        continue;
                    }
                    self.step_cpu()?;
                    continue;
                }
                let skip =
                    (self.bus.due - self.bus.cycles).min((end - self.next_cpu).div_ceil(div));
                self.bus.cycles += skip;
                self.next_cpu += skip * div;
                self.bus.now = self.next_cpu - div;
                self.bus.fallback.pc = self.hart.pc;
                continue;
            }
            if quiet && !self.hart.sleeping() {
                if !self.run_quiet(end) {
                    if self.bus.cycles >= self.bus.due || self.next_cpu >= end {
                        continue;
                    }
                    let pc = self.hart.pc;
                    self.execute()?;
                    if self.hart.pc > pc {
                        continue;
                    }
                }
            } else {
                repeat.reset();
                self.step_cpu()?;
                continue;
            }
            if std::mem::take(&mut self.bus.cache.disturbed) {
                repeat.reset();
            } else if let Some(period) = repeat.visit(&self.hart, self.bus.cycles) {
                let div = self.bus.div();
                let room = (self.bus.due.saturating_sub(self.bus.cycles))
                    .min(end.saturating_sub(self.next_cpu).div_ceil(div));
                let skip = room - room % period;
                self.bus.cycles += skip;
                self.next_cpu += skip * div;
                self.now = self.next_cpu;
                self.bus.now = self.next_cpu - div;
                repeat.reset();
            }
        }
        self.now = end;
        Ok(())
    }
}

impl System {
    /// Reset with G8U6 package wiring.
    pub fn g8u6() -> Self {
        let mut s = Self::default();
        s.bus.g8u6 = true;
        s
    }

    /// Whether PB1 and PB5 share one package pin (DS V2.3, note 5).
    pub fn is_g8u6(&self) -> bool {
        self.bus.g8u6
    }

    /// Bit time for the active asynchronous route on this pad.
    pub fn uart_bit_ticks(&self, port: PortId, pin: usize, tx: bool) -> Option<u64> {
        self.bus.uart_period(port as usize, pin, tx)
    }

    /// Inspect flash or SRAM without bus side effects.
    pub fn peek(&self, addr: u32, n: usize) -> Option<u64> {
        let data = if let Some(i) = elf::flash_offset(addr) {
            if self.bus.protected() {
                return None;
            }
            self.bus.flash.get(i..)?
        } else {
            self.bus.ram.get(addr.checked_sub(elf::SRAM)? as usize..)?
        };
        let mut buf = [0; 8];
        buf.get_mut(..n)?.copy_from_slice(data.get(..n)?);
        Some(u64::from_le_bytes(buf))
    }

    /// Current fallback policy.
    pub fn mmio_policy(&self) -> MmioPolicy {
        self.bus.fallback.policy
    }
}

pub mod board;
pub use board::{Board, Wiring};

impl System {
    /// Direct frame-level connection to SPI1.
    pub fn spi1(&mut self) -> &mut mimop::components::spi_target::SpiPort {
        &mut self.bus.buses.spi
    }
    /// Completed SPI1 frames.
    pub fn spi_frames(&self) -> u64 {
        self.bus.buses.frames
    }
    /// Direct transaction-level connection to I2C1.
    pub fn i2c1(&mut self) -> &mut mimop::components::i2c_target::I2cPort {
        &mut self.bus.buses.i2c.port
    }
}
impl System {
    /// Set measured (discharge clocks, charge clocks, millivolts) for one electrode.
    /// Both durations use system clocks. An empty table restores the live ADC input.
    pub fn set_touch_samples(
        &mut self,
        channel: u8,
        samples: &[(u64, u64, u32)],
    ) -> Result<(), String> {
        if channel >= 14
            || samples
                .iter()
                .enumerate()
                .any(|(i, &(d, c, _))| samples[..i].iter().any(|&(x, y, _)| (x, y) == (d, c)))
        {
            return Err("invalid TKEY channel or duplicate measurement".into());
        }
        self.bus.touch.retain(|s| s.0 != channel);
        self.bus
            .touch
            .extend(samples.iter().map(|&(d, c, mv)| (channel, d, c, mv)));
        Ok(())
    }

    /// Supply millivolts to AIN0–13. XIAO AIN10 takes the undivided battery voltage.
    pub fn set_adc_mv(&mut self, channel: u8, mv: u32) -> Result<(), String> {
        *self
            .bus
            .analog
            .get_mut(channel as usize)
            .ok_or("invalid ADC1 channel")? = Some(mv);
        self.analog_change()
    }
}

impl mimop::debug::DebugMachine for System {
    fn now(&self) -> mimop::time::Tick {
        mimop::time::Tick(self.now)
    }
    fn reg(&self, c: u8, r: u16) -> Option<u32> {
        if c != 0 {
            return None;
        }
        self.hart.debug_read(r)
    }
    fn put(&mut self, c: u8, r: u16, v: u32) -> bool {
        c == 0 && self.hart.debug_write(r, v)
    }
    fn read(&self, a: u32, b: &mut [u8]) -> usize {
        for (i, x) in b.iter_mut().enumerate() {
            let Some(v) = a.checked_add(i as u32).and_then(|a| self.peek(a, 1)) else {
                return i;
            };
            *x = v as u8
        }
        b.len()
    }
    fn patch(&mut self, a: u32, b: &[u8]) -> usize {
        let dst = if let Some(i) = elf::flash_offset(a) {
            if self.bus.protected() {
                return 0;
            }
            self.bus.flash.get_mut(i..)
        } else {
            a.checked_sub(elf::SRAM)
                .and_then(|i| self.bus.ram.get_mut(i as usize..))
        };
        let Some(dst) = dst.and_then(|d| d.get_mut(..b.len())) else {
            return 0;
        };
        dst.copy_from_slice(b);
        b.len()
    }
    fn execute(&mut self, _: u8) -> Result<(), String> {
        self.step_one()
    }
    fn read_modify_write(&self, _: u8, raw: u32) -> bool {
        mimop_riscv::qingke_v4::read_modify_write(raw)
    }
    fn access(&self, _: u8, raw: u32) -> Option<(u32, u32, bool)> {
        mimop_riscv::qingke_v4::debug_access(raw, |i| self.hart.x[i as usize])
    }
}
impl System {
    pub fn probe_reset(&mut self) -> Result<(), String> {
        self.waking_until = None;
        self.hart = Hart::default();
        self.hart.pc = self.entry;
        self.bus.reset()
    }
}
