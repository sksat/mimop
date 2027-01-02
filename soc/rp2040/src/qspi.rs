//! RP2040 QSPI pin, pad, SSI and XIP control registers.
mod stream;
use crate::bus::WriteKind;
use mimop::components::spi_nor::{LineLevel, LineLevels, SpiNor};
use mimop_rp_common::dw_apb_ssi::{DwApbSsi, XipReadiness};
use mimop_rp_common::io_bank::{QspiIo, QspiSource};

const PAD_RESET: [u32; 7] = [0, 0x56, 0x52, 0x52, 0x52, 0x52, 0x5a];

/// QSPI register and flash protocol state shared by the XIP and SIO paths.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Qspi {
    pub(crate) stream: stream::Stream,
    pub ssi: DwApbSsi,
    pub flash: SpiNor,
    pub(crate) io: QspiIo,
    #[serde(skip)]
    pub(crate) source: QspiSource,
    pads: [u32; 7],
    cache: mimop_rp_common::xip::XipCache,
    ready_at: u64,
    pub(crate) resume: [u64; 3],
    ram_read_wait: u64,
    warned_stale: bool,
    xip_ctrl: [u32; 9],
}

impl Default for Qspi {
    fn default() -> Self {
        Self {
            stream: Default::default(),
            ssi: DwApbSsi::default(),
            flash: {
                let mut f = SpiNor::default();
                f.changed_lines = Some(Default::default());
                f
            },
            io: QspiIo::new(6, &PAD_RESET),
            source: Default::default(),
            pads: PAD_RESET,
            cache: Default::default(),
            ready_at: 0,
            resume: [0; 3],
            ram_read_wait: 0,
            warned_stale: false,
            xip_ctrl: [3, 0, 3, 0, 0, 0, 0, 0, 0],
        }
    }
}

impl Qspi {
    pub(crate) fn validate_restored(
        &self,
        flash_size: usize,
    ) -> Result<(), mimop::state::StateError> {
        use mimop::state::StateError;
        if !self.cache.valid() || !self.stream.valid() {
            return Err(StateError::InvalidState("XIP stream".into()));
        }
        if self.flash.capacity != flash_size {
            return Err(StateError::InvalidState(
                "SPI NOR capacity differs from bus flash".into(),
            ));
        }
        self.ssi
            .validate_restored()
            .map_err(|reason| StateError::InvalidState(reason.into()))
    }
    /// Solders an erased flash of this type to the bus.
    pub(crate) fn set_flash(&mut self, chip: mimop::components::spi_nor::FlashChip) {
        self.flash = SpiNor::chip(chip);
        self.flash.changed_lines = Some(Default::default());
    }
    /// Reset the controller while preserving nonvolatile flash state.
    pub fn reset_ssi(&mut self, storage: &mut [u8]) {
        self.ssi.chip_reset(&mut self.flash, storage);
    }
    /// Reset IO overrides and release their SSI chip select override.
    pub fn reset_io(&mut self, now: u64, storage: &mut [u8]) {
        self.io.reset_io();
        let lines = self.lines();
        self.ssi
            .set_cs_override(None, now, &mut self.flash, storage, lines);
    }
    /// Restore QSPI pad reset settings.
    pub fn reset_pads(&mut self) {
        self.pads = PAD_RESET;
        for i in 1..7 {
            self.io.configure(i * 4, self.pads[i as usize], self.source);
        }
    }
    pub(crate) fn rom_flush(&mut self) {
        self.cache.flush();
        self.flash.changed_lines = Some(Default::default());
        self.ready_at = 0;
    }

    pub(crate) fn finish_flush(&mut self, now: u64) -> bool {
        if self.ready_at != 0 && now >= self.ready_at {
            self.ready_at = 0;
            return true;
        }
        false
    }
    pub(crate) fn ram_written(&mut self, now: u64) {
        self.ram_read_wait = now.saturating_add(1);
    }
    pub(crate) fn flushing(&self, now: u64) -> bool {
        now < self.ready_at
    }

    pub(crate) fn charge_read(&mut self, core: usize, addr: u32, now: u64, offset: u32) {
        let alias = addr >> 24;
        let until = if (0x10..=0x13).contains(&alias) {
            let enabled = self.xip_ctrl[0] & 9 == 1;
            let hit = enabled && alias < 0x12 && self.cache.lookup(offset, None).is_some();
            let bits = if enabled && alias & 1 == 0 { 64 } else { 32 };
            let cycles = if self.exact() && !hit {
                self.ssi.xip_cycles(bits)
            } else {
                0
            };
            let start = self.ready_at.max(now);
            if cycles == 0 {
                start
            } else {
                self.resume
                    .iter()
                    .copied()
                    .fold(start, u64::max)
                    .saturating_add(cycles)
            }
        } else if addr == 0x14000004 {
            self.ready_at.saturating_add(1)
        } else if alias == 0x15 && now != 0 && now == self.ram_read_wait {
            now.saturating_add(2)
        } else {
            return;
        };
        self.resume[core] = self.resume[core].max(until);
    }

    pub(crate) fn status(&self, now: u64) -> u32 {
        (self.stream.peek(0x14000008).unwrap() & !1) | u32::from(now >= self.ready_at)
    }
    pub(crate) fn ram_word(&mut self, addr: u32) -> Option<&mut [u8]> {
        if addr >> 24 != 0x15 || self.xip_ctrl[0] & 9 != 0 {
            return None;
        }
        let start = (addr & 0x3ffc) as usize;
        Some(&mut self.cache.ram()[start..start + 4])
    }
    pub(crate) fn configure_cache(&mut self, exact: bool, strict: bool) {
        self.cache.exact = exact;
        self.cache.strict = strict;
    }
    pub(crate) fn fault(&self) -> Option<u32> {
        self.cache.fault
    }
    pub(crate) fn counter(&mut self, offset: u32) -> u32 {
        self.cache.counter(offset, false)
    }
    pub(crate) fn cache_options(&self) -> (bool, bool) {
        (self.cache.exact, self.cache.strict)
    }
    pub(crate) fn exact(&self) -> bool {
        self.cache.exact
    }
    pub(crate) fn exact_word(&mut self, alias: u32, a: u32, data: &[u8]) -> Option<u32> {
        let enabled = self.xip_ctrl[0] & 9 == 1;
        let current: [u8; 8] = data.get((a & !7) as usize..)?.first_chunk().copied()?;
        let hit = if enabled && alias < 0x12 {
            self.cache.lookup(a, None)
        } else {
            None
        };
        self.cache.record(hit.is_some());
        let line = hit.unwrap_or_else(|| {
            if enabled && alias & 1 == 0 {
                self.cache.fill(a, current, None, false);
            }
            current
        });
        if line != current && !self.stale_allowed(a) {
            return None;
        }
        let start = (a & 4) as usize;
        Some(u32::from_le_bytes(
            line[start..start + 4].try_into().unwrap(),
        ))
    }
    pub(crate) fn needs_lookup(&self) -> bool {
        self.cache.exact || self.stale() || self.ready_at != 0
    }
    pub(crate) fn stale(&self) -> bool {
        self.xip_ctrl[0] & 9 == 1
            && self
                .flash
                .changed_lines
                .as_ref()
                .is_some_and(|lines| !lines.is_empty())
    }
    pub(crate) fn cached_word(&mut self, addr: u32) -> Option<u32> {
        if !self.stale() {
            return None;
        }
        let line = self.flash.changed_lines.as_ref()?.get(&(addr & !7))?;
        let line = *line;
        if !self.stale_allowed(addr) {
            return None;
        }
        let start = (addr & 4) as usize;
        Some(u32::from_le_bytes(
            line[start..start + 4].try_into().unwrap(),
        ))
    }
    fn stale_allowed(&mut self, a: u32) -> bool {
        let address = 0x10000000 + a;
        if self.cache.strict {
            self.cache.fault = Some(address);
            return false;
        }
        if !std::mem::replace(&mut self.warned_stale, true) {
            eprintln!("stale XIP read at {address:#010x}, flush after modifying flash");
        }
        true
    }
    pub(crate) fn invalidate(&mut self, addr: u32) -> bool {
        if addr >> 24 == 0x10 {
            if let Some(lines) = &mut self.flash.changed_lines {
                lines.remove(&(addr & 0xfffff8));
            }
            self.cache.maintain((addr & 0xfffff8) | 2, None);
            true
        } else {
            self.xip_ctrl[0] & 2 == 0
        }
    }

    pub fn reset_xip_ctrl(&mut self) {
        self.cache.flush();
        self.flash.changed_lines = Some(Default::default());
        self.ready_at = 0;
        self.resume = [0; 3];
        self.ram_read_wait = 0;
        self.xip_ctrl = [3, 0, 3, 0, 0, 0, 0, 0, 0];
        self.stream = Default::default();
    }
    /// Whether an address belongs to a QSPI related register bank.
    pub fn contains(addr: u32) -> bool {
        (0x1400_0000..0x1400_4000).contains(&addr)
            || (0x1800_0000..0x1800_1000).contains(&addr)
            || (0x4001_8000..0x4001_c000).contains(&addr)
            || (0x4002_0000..0x4002_4000).contains(&addr)
    }

    /// Effective input bias of the four serial data lanes.
    pub fn lines(&self) -> LineLevels {
        LineLevels(std::array::from_fn(|lane| {
            let pad = self.pads[lane + 2];
            if pad & 0x80 == 0 {
                LineLevel::Driven
            } else if pad & 0x08 != 0 {
                LineLevel::PullUp
            } else if pad & 0x04 != 0 {
                LineLevel::PullDown
            } else {
                LineLevel::Floating
            }
        }))
    }

    fn signals(&self, bootsel: bool) -> QspiSource {
        QspiSource {
            bootsel,
            cs_low: self.ssi.own_ss_low(),
            ..self.source
        }
    }
    pub fn ss_level(&self, bootsel: bool) -> bool {
        self.hi_in(bootsel) & 2 != 0
    }
    pub fn hi_in(&self, bootsel: bool) -> u32 {
        self.io.inputs(self.signals(bootsel))
    }
    pub(crate) fn settle(&mut self, bootsel: bool) -> u32 {
        self.source = self.signals(bootsel);
        self.io.settle(self.source);
        self.io.inputs(self.source)
    }

    fn cs_override(&self) -> Option<bool> {
        if self.io.bank.funcsel(1) != 0 {
            return None;
        }
        match (self.io.bank.read(12) >> 8) & 3 {
            2 => Some(true),
            3 => Some(false),
            _ => None,
        }
    }

    /// Whether the current SSI and CS state permits XIP reads.
    pub fn readiness(&self) -> XipReadiness {
        if self.cs_override().is_some() {
            XipReadiness::Busy
        } else {
            self.ssi.xip_readiness(&self.flash)
        }
    }

    /// Inspect registers without advancing or consuming timed SSI state.
    pub fn peek(&self, addr: u32, bootsel: bool) -> u32 {
        let base = addr & !0x3fff;
        let offset = addr & 0xfff;
        match base {
            0x1800_0000 => self.ssi.peek_reg(offset),
            0x4001_8000 => self.io.read(offset, self.signals(bootsel), 0),
            0x4002_0000 => self.pads.get((offset / 4) as usize).copied().unwrap_or(0),
            0x1400_0000 => {
                if offset == 8 {
                    3
                } else {
                    self.xip_ctrl
                        .get((offset / 4) as usize)
                        .copied()
                        .unwrap_or(0)
                }
            }
            _ => 0,
        }
    }

    /// Timed SSI reads can advance transfers; other registers are pure reads. The SSI counts
    /// ticks, the flash busy time runs in `time`.
    pub fn read(
        &mut self,
        addr: u32,
        now: u64,
        time: u64,
        storage: &mut [u8],
        bootsel: bool,
    ) -> u32 {
        if (0x1800_0000..0x1800_1000).contains(&addr) {
            self.flash.set_time(time, crate::timer::TICKS_PER_US);
            let lines = self.lines();
            self.ssi
                .read_reg(addr & 0xfff, now, &mut self.flash, storage, lines)
        } else {
            self.peek(addr, bootsel)
        }
    }

    /// Write a QSPI register and route CS changes through the SSI model.
    pub fn write(
        &mut self,
        addr: u32,
        value: u32,
        kind: WriteKind,
        now: u64,
        time: u64,
        storage: &mut [u8],
    ) {
        let base = addr & !0x3fff;
        self.flash.set_time(time, crate::timer::TICKS_PER_US);
        let offset = addr & 0xfff;
        let lines = self.lines();
        match base {
            0x1800_0000 => {
                let effective = if kind == WriteKind::Normal || (0x60..=0xec).contains(&offset) {
                    value
                } else {
                    kind.apply(self.ssi.peek_reg(offset), value)
                };
                self.ssi
                    .write_reg(offset, effective, now, &mut self.flash, storage, lines);
            }
            0x4001_8000 => {
                self.io.write(offset, value, kind, self.source);
                if offset == 12 {
                    let override_cs = self.cs_override();
                    self.ssi
                        .set_cs_override(override_cs, now, &mut self.flash, storage, lines);
                }
            }
            0x4002_0000 if offset < 0x1c => {
                let index = (offset / 4) as usize;
                let mask = if index == 0 { 1 } else { 0xff };
                self.pads[index] = kind.apply(self.pads[index], value) & mask;
                self.io.configure(offset, self.pads[index], self.source);
            }
            0x1400_0000 if offset < 0x24 => {
                let index = (offset / 4) as usize;
                if matches!(index, 3 | 4) {
                    self.cache.counter(offset, true);
                } else if index == 1 && kind.apply(0, value) & 1 != 0 {
                    self.rom_flush();
                    self.ready_at = now.saturating_add(1025);
                } else if index == 0 {
                    let ctrl = kind.apply(self.xip_ctrl[0], value);
                    self.xip_ctrl[0] = ctrl & if ctrl & 8 != 0 { 0xa } else { 0xb };
                } else if index > 4 {
                    self.xip_ctrl[index] = kind.apply(self.xip_ctrl[index], value);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    /// RP2040 §2.6.3.1–2. Tag flush leaves both ways of data RAM intact.
    #[test]
    fn flush_deadline_survives_restore() {
        let mut q = Qspi::default();
        assert!(q.ram_word(0x15000000).is_none());
        q.write(0x14000000, 0, WriteKind::Normal, 0, 0, &mut []);
        q.ram_word(0x15002000)
            .unwrap()
            .copy_from_slice(&42u32.to_le_bytes());
        q.write(0x14000004, 1, WriteKind::Normal, 50, 50, &mut []);
        assert_eq!(q.status(100) & 1, 0);
        let mut q: Qspi = postcard::from_bytes(&postcard::to_allocvec(&q).unwrap()).unwrap();
        assert_eq!(q.status(1074) & 1, 0);
        assert_eq!(q.status(1075) & 1, 1);
        assert_eq!(q.ram_word(0x15ffe000).unwrap(), 42u32.to_le_bytes());
    }
}

#[test]
fn exact_alias_lookup_allocation() {
    // RP2040 §2.6.3.1 and §2.6.3.3. Nonallocating misses never become hits.
    let mut q = Qspi::default();
    q.configure_cache(true, false);
    for alias in [0x11, 0x11, 0x10, 0x11, 0x12, 0x13, 0x10] {
        q.exact_word(alias, 0, &[42; 8]);
    }
    assert_eq!(q.counter(12), 2);
    assert_eq!(q.counter(16), 7);
}
