//! RP2350 QMI and its external SPI NOR connection (datasheet §12.14).
//!
//! The flat XIP array is exposed only when the configured transaction is
//! equivalent to a read of that array for every address and protocol state.

use mimop::components::spi_nor::{FlashChip, LineLevel, LineLevels, SpiNor};
use mimop::derived_clock::DerivedClock;
use mimop_rp_common::bus::SimpleBus;
use std::collections::VecDeque;
mod psram;
mod timing;

pub const BASE: u32 = 0x400d_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ReadPath {
    Plain,
    Slow,
}

#[derive(Clone, Copy)]
struct ReadFormat {
    address_width: u32,
    suffix_width: u32,
    dummy_width: u32,
    data_width: u32,
    dummy_bits: u32,
    suffix: bool,
    needs_qe: bool,
}

impl ReadFormat {
    fn for_command(command: u8) -> Option<Self> {
        let shape = match command {
            0x03 => (0, 0, 0, 0, 0, false, false),
            0x0b => (0, 0, 0, 0, 8, false, false),
            0x3b => (0, 0, 0, 1, 16, false, false),
            0x6b => (0, 0, 0, 2, 32, false, true),
            0xbb => (1, 1, 1, 1, 0, true, false),
            0xeb => (2, 2, 2, 2, 16, true, true),
            _ => return None,
        };
        Some(Self {
            address_width: shape.0,
            suffix_width: shape.1,
            dummy_width: shape.2,
            data_width: shape.3,
            dummy_bits: shape.4,
            suffix: shape.5,
            needs_qe: shape.6,
        })
    }

    fn qmi_format(self, prefix: bool) -> Option<u32> {
        // QMI encodes dummy length in four-bit units; the SPI NOR model's
        // 6Bh 32-bit dummy phase has no representable QMI setting.
        if self.dummy_bits > 28 {
            return None;
        }
        Some(
            self.address_width << 2
                | self.suffix_width << 4
                | self.dummy_width << 6
                | self.data_width << 8
                | u32::from(prefix) << 12
                | u32::from(self.suffix) << 15
                | (self.dummy_bits / 4) << 16,
        )
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Qmi {
    pub flash: SpiNor,
    direct_csr: u32,
    registers: [u32; 21],
    rx: VecDeque<u16>,
    tx: VecDeque<u32>,
    generation: u64,
    xip_ctrl: u32,
    stream_addr: u32,
    stream_ctr: u32,
    stream_fifo: std::collections::VecDeque<u32>,
    read_path: ReadPath,
    cache: Box<mimop_rp_common::xip::XipCache>,
    psram: Option<psram::Psram>,
    pub(crate) e11: bool,
    flash_override: bool,
    warned_stale: bool,
    #[serde(skip)]
    warned_timing: bool,
    #[serde(skip)]
    nonsecure: bool,
    #[serde(skip)]
    restricted: bool,
    timing: Box<timing::Timing>,
    #[serde(skip)]
    request: (u64, usize),
    /// Time of a clk_sys cycle. The flash chip has its own clock.
    #[serde(skip, default = "nominal_timebase")]
    timebase: DerivedClock,
}

fn nominal_timebase() -> DerivedClock {
    DerivedClock::new(1, 1)
}

impl Default for Qmi {
    fn default() -> Self {
        let mut registers = [0; 21];
        for base in [0x0c, 0x20] {
            registers[base / 4] = 0x4000_0004;
            registers[(base + 4) / 4] = 0x1000;
            registers[(base + 8) / 4] = 0xa003;
            registers[(base + 12) / 4] = 0x1000;
            registers[(base + 16) / 4] = 0xa002;
        }
        for index in 0..8 {
            registers[(0x34 / 4) + index] = 0x0400_0000 | (((index as u32) & 3) << 10);
        }
        Self {
            flash: {
                let mut f = SpiNor::default();
                f.changed_lines = Some(Default::default());
                f
            },
            direct_csr: 0x0180_0000,
            registers,
            rx: VecDeque::new(),
            tx: VecDeque::new(),
            generation: 0,
            xip_ctrl: 0x83,
            stream_addr: 0,
            stream_ctr: 0,
            stream_fifo: Default::default(),
            read_path: ReadPath::Plain,
            cache: Default::default(),
            psram: None,
            e11: false,
            flash_override: false,
            warned_stale: false,
            warned_timing: false,
            nonsecure: false,
            restricted: false,
            timing: Default::default(),
            request: (0, 0),
            timebase: nominal_timebase(),
        }
    }
}

impl Qmi {
    pub(crate) fn validate_restored(&self, bus: &SimpleBus) -> Result<(), String> {
        if self.stream_fifo.len() > 2 {
            return Err("invalid XIP stream FIFO".into());
        }
        if self.rx.len() > 4 || self.tx.len() > 4 {
            return Err("QMI direct FIFO level exceeds four entries".into());
        }
        let parked = bus.memory(SimpleBus::PARKED);
        let storage_valid = parked.base() == 0x1000_0000
            && parked.is_read_only()
            && ((parked.size() == self.flash.capacity && bus.xip().size() == 0)
                || (parked.size() == 0 && bus.xip().size() == self.flash.capacity));
        if self
            .psram
            .as_ref()
            .is_some_and(|r| r.bytes.len() != 8 << 20)
            || !storage_valid
            || self.read_path != self.classify_read_path()
            || !self.cache.valid()
            || self.flash_override != self.cache.has_flash_override()
        {
            return Err("QMI flash or cache geometry is invalid".into());
        }
        Ok(())
    }

    pub fn reset_controller(&mut self, bus: &mut SimpleBus) {
        let flash = std::mem::take(&mut self.flash);
        let generation = self.generation.wrapping_add(1);
        let mode = (
            self.cache.exact,
            self.cache.strict,
            self.e11,
            self.restricted,
        );
        let psram = self.psram.take();
        *self = Self::with_flash(FlashChip {
            bytes: flash.capacity,
            jedec: flash.jedec_id,
        });
        (
            self.cache.exact,
            self.cache.strict,
            self.e11,
            self.restricted,
        ) = mode;
        self.psram = psram;
        self.flash = flash;
        self.flash.changed_lines = Some(Default::default());
        self.generation = generation;
        self.refresh_read_path();
        self.sync_xip(bus);
    }

    pub(crate) fn transfer_xip<const N: usize>(
        &mut self,
        bus: &mut SimpleBus,
        address: u32,
        write: Option<u32>,
        nonsecure: bool,
    ) -> Option<u32> {
        if !address.is_multiple_of(N as u32) {
            return None;
        }
        self.nonsecure = nonsecure;
        let result = if let Some(value) = write {
            if address >> 26 == 6 {
                if self.allowed(address) {
                    self.maintain(bus, address);
                    Some(0)
                } else {
                    None
                }
            } else {
                self.write_alias(
                    bus,
                    address,
                    *value.to_le_bytes().first_chunk::<N>().unwrap(),
                )
                .then_some(0)
            }
        } else {
            self.read_alias::<N>(bus, address).map(|bytes| {
                let mut word = [0; 4];
                word[..N].copy_from_slice(&bytes);
                u32::from_le_bytes(word)
            })
        };
        self.nonsecure = false;
        result
    }

    fn cache_enabled(&self) -> bool {
        self.xip_ctrl & (1 << u32::from(self.nonsecure)) != 0
    }

    fn way(&self) -> Option<bool> {
        (self.xip_ctrl & 512 != 0).then_some(self.nonsecure)
    }

    fn allowed(&self, address: u32) -> bool {
        self.allowed_for(address, self.nonsecure)
    }

    pub(crate) fn allowed_for(&self, address: u32, nonsecure: bool) -> bool {
        match address >> 26 {
            5 => self.xip_ctrl & (16 << u32::from(nonsecure)) == 0,
            6 => !nonsecure || self.xip_ctrl & 256 != 0,
            7 => self.xip_ctrl & (64 << u32::from(nonsecure)) == 0,
            _ => true,
        }
    }

    pub fn read_cache_ram<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        if address >> 26 != 4 || !self.cache_enabled() {
            return None;
        }
        let bytes = self.cache.lookup(address & 0x3ffffff, self.way())?;
        let start = (address & 7) as usize;
        bytes.get(start..start + N)?.try_into().ok()
    }

    pub(crate) fn write_is_read(&self, address: u32) -> bool {
        matches!(address >> 24, 0x10 | 0x11 | 0x14 | 0x15 | 0x1c | 0x1d)
            && self.xip_ctrl & (1024 << ((address >> 24) & 1)) == 0
    }

    pub(crate) fn write_alias<const N: usize>(
        &mut self,
        bus: &mut SimpleBus,
        address: u32,
        bytes: [u8; N],
    ) -> bool {
        if address >> 28 != 1 || !address.is_multiple_of(N as u32) || !self.allowed(address) {
            return false;
        }
        if self.write_is_read(address) {
            return self.read_alias::<N>(bus, address).is_some();
        }
        let hit = self.read_cache_ram::<N>(address).is_some();
        if hit {
            if !self.write_cache_ram(address, bytes) {
                return false;
            }
        } else if matches!(address >> 24, 0x10 | 0x14 | 0x1c) {
            if self.xip_blocked() {
                return false;
            }
            if address >> 24 == 0x10 && self.cache_enabled() {
                let Some(mut line) = self.downstream::<8>(bus, address & !7) else {
                    return false;
                };
                let start = (address & 7) as usize;
                line[start..start + N].copy_from_slice(&bytes);
                let offset = address & 0xffffff;
                let victim = self.cache.fill(offset, line, self.way(), self.cache.exact);
                self.propagate(bus, victim);
                if !self.cache.store(offset, line, self.way())
                    && !self.flash_write(bus, address, &bytes)
                {
                    return false;
                }
            } else if !self.flash_write(bus, address, &bytes) {
                return false;
            }
        } else if !self.psram_write(address, &bytes, Some(bus)) {
            return false;
        }
        self.cache.record(hit);
        true
    }

    fn propagate(&mut self, bus: &mut SimpleBus, old: Option<mimop_rp_common::xip::Writeback>) {
        if let Some((a, line)) = old
            && a < 0x1000000
        {
            if !self.flash_write(bus, a | 0x10000000, &line) {
                eprintln!("QMI writeback rejected at {a:#x}");
            }
        } else {
            self.writeback(old);
        }
    }

    fn flash_write(&mut self, bus: &mut SimpleBus, a: u32, data: &[u8]) -> bool {
        let addr = if a >> 24 == 0x1c {
            a & 0xffffff
        } else if let Some(v) = self.translate_address(a) {
            v
        } else {
            return false;
        };
        self.charge(a, data.len(), true);
        let storage = bus.flash_array_mut().as_mut_slice();
        self.sync_flash(self.request.0);
        let Some(lanes) = self.flash_header(addr, 0x18 / 4, storage) else {
            return false;
        };
        for &byte in data {
            self.flash
                .shift(byte.into(), 8, lanes, LineLevels::default(), storage);
        }
        self.flash.set_selected(false, storage);
        self.refresh_read_path();
        self.sync_xip(bus);
        true
    }

    pub fn write_cache_ram<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> bool {
        if address >> 26 != 4 || !self.cache_enabled() {
            return self.psram_write(address, &bytes, None);
        }
        let a = address & 0x3ffffff;
        let Some(mut line) = self.cache.lookup(a, self.way()) else {
            return self.psram_write(address, &bytes, None);
        };
        if address >> 24 < 0x12 && self.xip_ctrl & (1024 << ((address >> 24) & 1)) == 0 {
            return true;
        }
        let start = (address & 7) as usize;
        let Some(dst) = line.get_mut(start..start + N) else {
            return false;
        };
        dst.copy_from_slice(&bytes);
        self.generation = self.generation.wrapping_add(1);
        self.cache.store(a, line, self.way())
    }

    pub(crate) fn maintain(&mut self, bus: &mut SimpleBus, address: u32) {
        if self.xip_ctrl & 8 != 0 {
            return;
        }
        if let Some(lines) = &mut self.flash.changed_lines {
            match address & 7 {
                0 if !lines.is_empty() => lines.retain(|a, _| a & 0x3ff8 != address & 0x3ff8),
                2 | 7 => {
                    lines.remove(&(address & 0x3fffff8));
                }
                _ => {}
            }
        }
        let old = self.cache.maintain(address & 0x3ffffff, self.way());
        self.propagate(bus, old);
        let retag = self.e11 && old.is_some() && address & 7 == 1;
        if retag {
            self.cache.retag_after_clean(address)
        }
        if retag || self.flash_override || address & 7 == 7 {
            self.flash_override = self.cache.has_flash_override();
        }
        self.cache_maintenance();
        self.refresh_read_path();
        self.sync_xip(bus);
    }
    pub fn with_flash(chip: FlashChip) -> Self {
        let mut qmi = Self {
            flash: SpiNor::chip(chip),
            ..Self::default()
        };
        qmi.flash.changed_lines = Some(Default::default());
        if chip.bytes > 0x0100_0000 {
            qmi.read_path = ReadPath::Slow;
        }
        qmi
    }
    /// Solders an erased flash of this type to the bus, which holds its array already.
    pub(crate) fn set_flash(&mut self, bus: &mut SimpleBus, chip: FlashChip) {
        self.flash = SpiNor::chip(chip);
        self.flash.changed_lines = Some(Default::default());
        self.refresh_read_path();
        self.sync_xip(bus);
    }
    pub fn flash_chip(&self) -> FlashChip {
        FlashChip {
            bytes: self.flash.capacity,
            jedec: self.flash.jedec_id,
        }
    }

    pub fn flash_size(&self, bus: &SimpleBus) -> usize {
        self.plain_bytes(bus).len()
    }

    pub fn translate_address(&self, virtual_address: u32) -> Option<u32> {
        let index = ((virtual_address >> 22) & 7) as usize;
        let reg = self.registers[(0x34 / 4) + index];
        let sector = (virtual_address >> 12) & 0x3ff;
        if sector > (reg >> 16) & 0x7ff {
            return None;
        }
        Some(((((reg & 0xfff) + sector) & 0xfff) << 12) | (virtual_address & 0xfff))
    }

    /// Bound direct instruction fetches by the nearest exceptional lines.
    pub(crate) fn fetch_range(&self, bus: &SimpleBus, pc: u32) -> Option<std::ops::Range<u32>> {
        let flash = bus.memory(SimpleBus::PARKED);
        if self.cache.exact
            || self.restricted
            || self.xip_ctrl & 1024 != 0
            || self.read_path != ReadPath::Plain
            || !flash.contains(pc)
            || pc & 1 != 0
        {
            return None;
        }
        let offset = pc - flash.base();
        let mut lo = 0;
        let mut hi = flash.size() as u32;
        if let Some(lines) = &self.flash.changed_lines {
            if let Some((&a, _)) = lines.range(..=offset).next_back() {
                lo = a + 8
            }
            if let Some((&a, _)) = lines.range(offset..).next() {
                hi = hi.min(a)
            }
        }
        if self.flash_override {
            for a in self.cache.overrides() {
                if a <= offset {
                    lo = lo.max(a + 8)
                } else {
                    hi = hi.min(a)
                }
            }
        }
        (lo <= offset && offset < hi).then(|| flash.base() + lo..flash.base() + hi)
    }

    pub fn plain_bytes<'a>(&'a self, bus: &'a SimpleBus) -> &'a [u8] {
        if bus.xip().size() == 0 {
            bus.memory(SimpleBus::PARKED).as_slice()
        } else {
            bus.xip().as_slice()
        }
    }

    pub fn write_mapped(
        &mut self,
        bus: &mut SimpleBus,
        offset: u32,
        value: u32,
        lines: LineLevels,
    ) {
        self.write_with_lines(offset, value, lines, bus.flash_array_mut().as_mut_slice());
        self.sync_xip(bus);
    }

    pub fn read_mapped<const N: usize>(&mut self, bus: &mut SimpleBus, address: u32) -> [u8; N] {
        let out = self.xip_read(address, bus.flash_array_mut().as_mut_slice());
        self.sync_xip(bus);
        out
    }

    pub(crate) fn probe_xip(&self, address: u32, width: u32, write: bool, ns: bool) -> bool {
        if !self.allowed_for(address, ns) {
            return false;
        }
        if address >> 26 == 6 {
            return write;
        }
        if !address.is_multiple_of(width) {
            return false;
        }
        if address >> 26 == 4
            && self.xip_ctrl & (1 << u32::from(ns)) != 0
            && self
                .cache
                .lookup(
                    address & 0x3ffffff,
                    (self.xip_ctrl & 512 != 0).then_some(ns),
                )
                .is_some()
        {
            return true;
        }
        if write && !self.write_is_read(address) && address >> 24 & 1 != 0 && self.psram.is_none() {
            return false;
        }
        if self.xip_blocked() {
            return false;
        }
        let offset = address & 0x00ff_ffff;
        match address >> 24 {
            0x11 | 0x15 => self.translate_address(address).is_some(),
            0x1d => true,
            0x10 | 0x14 | 0x1c => {
                let physical = if address >> 24 == 0x1c {
                    Some(offset)
                } else {
                    self.translate_address(offset)
                };
                physical.is_some()
            }
            _ => false,
        }
    }
    pub fn configure_cache(&mut self, bus: &mut SimpleBus, exact: bool, strict: bool) {
        if self.cache.exact != exact {
            self.cache_maintenance();
        }
        self.cache.exact = exact;
        self.cache.strict = strict;
        self.sync_xip(bus);
    }
    pub(crate) fn exact(&self) -> bool {
        self.cache.exact
    }
    pub(crate) fn fault(&self) -> Option<u32> {
        self.cache.fault
    }
    fn stale_allowed(&mut self, address: u32) -> bool {
        if self.cache.strict {
            self.cache.fault = Some(address);
            return false;
        }
        if !std::mem::replace(&mut self.warned_stale, true) {
            eprintln!("stale XIP read at {address:#010x}, invalidate after modifying flash");
        }
        true
    }
    pub(crate) fn read_alias<const N: usize>(
        &mut self,
        bus: &mut SimpleBus,
        address: u32,
    ) -> Option<[u8; N]> {
        if !self.allowed(address) {
            return None;
        }
        if let Some(bytes) = self.read_cache_ram(address) {
            self.cache.record(true);
            if address >> 24 == 0x10
                && self.xip_ctrl & 1024 == 0
                && !self.cache.pinned(address & 0xffffff, self.way())
                && let Some(i) = self.translate_address(address)
                && let Some(old) = self.cache.lookup(address & 0xffffff, self.way())
                && let Some(now) = self
                    .plain_bytes(bus)
                    .get((i & !7) as usize..)
                    .and_then(|s| s.first_chunk::<8>())
                && now != &old
                && !self.stale_allowed(address)
            {
                return None;
            }
            return Some(bytes);
        }
        if self.cache.exact && address >> 26 == 4 && self.cache_enabled() {
            let line = self.downstream::<8>(bus, address & !7)?;
            self.cache.record(false);
            let victim = self.cache.fill(address & 0x3ffffff, line, self.way(), true);
            self.propagate(bus, victim);
            let start = (address & 7) as usize;
            return line.get(start..start + N)?.try_into().ok();
        }
        let result = self.downstream(bus, address)?;
        self.cache.record(false);
        Some(result)
    }
    fn downstream<const N: usize>(&mut self, bus: &mut SimpleBus, address: u32) -> Option<[u8; N]> {
        let (offset, m1, translated) = if (0x1000_0000..0x1100_0000).contains(&address) {
            ((address - 0x1000_0000) as usize, false, true)
        } else if (0x1400_0000..0x1500_0000).contains(&address) {
            ((address - 0x1400_0000) as usize, false, true)
        } else if (0x1c00_0000..0x1d00_0000).contains(&address) {
            ((address - 0x1c00_0000) as usize, false, false)
        } else if (0x1100_0000..0x1200_0000).contains(&address) {
            ((address - 0x1100_0000) as usize, true, true)
        } else if (0x1500_0000..0x1600_0000).contains(&address) {
            ((address - 0x1500_0000) as usize, true, true)
        } else if (0x1d00_0000..0x1e00_0000).contains(&address) {
            ((address - 0x1d00_0000) as usize, true, false)
        } else {
            return None;
        };
        if self.xip_blocked() {
            return None;
        }
        self.charge(address, N, false);
        if m1 {
            if translated {
                self.translate_address(address)?;
            }
            if self.psram.is_some() {
                return self.psram_read(address);
            }
            return Some([0xff; N]);
        }
        let physical = if translated {
            self.translate_address(address)?
        } else {
            offset as u32
        };
        // The flash ignores the address bits above its size.
        let physical = physical & (self.flash.capacity as u32 - 1);
        if !self.cache.exact
            && address >> 24 == 0x10
            && self.cache_enabled()
            && let Some(old) = self
                .flash
                .changed_lines
                .as_ref()
                .and_then(|lines| lines.get(&(physical & !7)))
        {
            let old = *old;
            if !self.stale_allowed(address) {
                return None;
            }
            return old.get(offset % 8..offset % 8 + N)?.try_into().ok();
        }
        if self.read_path() == ReadPath::Plain {
            return self
                .plain_bytes(bus)
                .get(physical as usize..)?
                .first_chunk()
                .copied();
        }
        Some(self.read_mapped::<N>(bus, physical))
    }

    /// Debugger view of an XIP alias: the stored flash byte, without driving
    /// an SPI NOR transaction, so host reads never change protocol state.
    pub(crate) fn host_read8(&self, bus: &SimpleBus, address: u32) -> Option<u8> {
        if let Some([byte]) = self.read_cache_ram::<1>(address) {
            return Some(byte);
        }
        let (offset, m1, translated) = match address >> 24 {
            0x10 | 0x14 => (address & 0x00ff_ffff, false, true),
            0x1c => (address & 0x00ff_ffff, false, false),
            0x11 | 0x15 | 0x1d => (address & 0x00ff_ffff, true, false),
            _ => return None,
        };
        if m1 {
            if let Some(ram) = &self.psram {
                return ram.bytes.get(self.physical(address)?).copied();
            }
            return Some(0xff);
        }
        let physical = if translated {
            self.translate_address(offset)?
        } else {
            offset
        };
        let physical = physical & (self.flash.capacity as u32 - 1);
        self.plain_bytes(bus).get(physical as usize).copied()
    }

    pub fn read_xip_ctrl_mapped(&mut self, bus: &mut SimpleBus, offset: u32) -> u32 {
        let value = self.read_xip_ctrl(offset, bus.flash_array_mut().as_mut_slice());
        self.sync_xip(bus);
        value
    }

    pub fn write_xip_ctrl_mapped(&mut self, bus: &mut SimpleBus, offset: u32, value: u32) {
        self.write_xip_ctrl(offset, value, bus.flash_array_mut().as_mut_slice());
        self.sync_xip(bus);
    }

    pub(crate) fn restrict_xip(&mut self, bus: &mut SimpleBus, restricted: bool) {
        if self.restricted != restricted {
            self.restricted = restricted;
            self.generation = self.generation.wrapping_add(1);
            self.sync_xip(bus);
        }
    }
    fn sync_xip(&mut self, bus: &mut SimpleBus) {
        let enabled = self.xip_ctrl & 1024 == 0
            && !self.restricted
            && !self.cache.exact
            && self.read_path() == ReadPath::Plain
            && !((self.flash_override
                || self
                    .flash
                    .changed_lines
                    .as_ref()
                    .is_some_and(|l| !l.is_empty()))
                && self.xip_ctrl & 9 == 1);
        bus.map_xip(enabled);
    }

    pub fn stream_ready(&self) -> bool {
        !self.stream_fifo.is_empty()
    }
    fn refill(&mut self, storage: &mut [u8]) {
        while self.stream_ctr != 0 && self.stream_fifo.len() < 2 {
            let bytes = self.xip_read::<4>(self.stream_addr, storage);
            self.stream_fifo.push_back(u32::from_le_bytes(bytes));
            self.stream_addr = self.stream_addr.wrapping_add(4);
            self.stream_ctr -= 1;
        }
    }
    pub fn read_xip_ctrl(&mut self, offset: u32, storage: &mut [u8]) -> u32 {
        match offset {
            0 => self.xip_ctrl,
            12 | 16 => self.cache.counter(offset, false),
            8 => [2, 0, 4][self.stream_fifo.len()],
            0x14 => self.stream_addr,
            0x18 => self.stream_ctr,
            0x1c => {
                let v = self.stream_fifo.pop_front().unwrap_or(0);
                self.refill(storage);
                v
            }
            _ => 0,
        }
    }

    pub fn write_xip_ctrl(&mut self, offset: u32, value: u32, storage: &mut [u8]) {
        match offset {
            0 => {
                self.xip_ctrl = value & if value & 8 != 0 { 0xff8 } else { 0xffb };
                self.generation = self.generation.wrapping_add(1);
                self.refresh_read_path();
            }
            12 | 16 => {
                self.cache.counter(offset, true);
            }
            0x14 => self.stream_addr = value & !3,
            0x18 => {
                self.stream_ctr = value & 0x003f_ffff;
                self.refill(storage);
            }
            _ => {}
        }
    }

    pub(crate) fn rom_update(
        &mut self,
        bus: &mut SimpleBus,
        offset: usize,
        len: usize,
        program: Option<&[u8]>,
    ) -> Option<()> {
        let array = bus.flash_array_mut();
        mimop_rp_common::xip::rom_update(
            &mut self.flash,
            array.as_mut_slice(),
            offset,
            len,
            program,
        )?;
        self.cache_maintenance();
        self.sync_xip(bus);
        Some(())
    }
    pub(crate) fn rom_flush(&mut self, bus: &mut SimpleBus) {
        self.flash.changed_lines = Some(Default::default());
        self.cache.flush();
        self.flash_override = false;
        self.cache_maintenance();
        self.sync_xip(bus);
    }
    pub fn cache_maintenance(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn generation(&self) -> u64 {
        self.generation
            .wrapping_add(self.flash.modification_generation())
    }

    pub(crate) fn begin_access(&mut self, now: u64, master: usize) {
        self.request = (now, master);
    }
    pub(crate) fn waiting_bank(&self, master: usize) -> u8 {
        self.timing.port[master]
    }
    pub(crate) fn stalled(&self, master: usize, now: u64) -> bool {
        self.timing.resume[master] > now
    }
    pub(crate) fn active_transfer(&self, now: u64) -> bool {
        self.timing.direct.is_some() || self.timing.resume.iter().any(|&t| t > now)
    }
    fn charge(&mut self, address: u32, len: usize, write: bool) {
        if !self.cache.exact {
            return;
        }
        let (now, master) = self.request;
        let bank = address >> 24 & 1;
        let i = 3 + 5 * bank as usize;
        let fmt = self.registers[i + if write { 3 } else { 1 }];
        let physical = if address >> 26 == 7 {
            address & 0xffffff
        } else if let Some(a) = self.translate_address(address) {
            a
        } else {
            return;
        };
        self.timing.transfer(
            now,
            physical | bank << 24,
            len as u32,
            write,
            self.registers[i],
            fmt,
        );
        self.timing.port[master] = (address >> 3) as u8 & 1;
        self.timing.resume[master] = self.timing.done;
    }
    fn start_direct(&mut self, now: u64) {
        if !self.direct_enabled() || self.timing.direct.is_some() || self.rx.len() >= 4 {
            return;
        }
        if let Some(word) = self.tx.pop_front() {
            self.direct_byte(now.max(self.timing.done), word, word & 0x40000 == 0);
        }
    }
    fn direct_byte(&mut self, start: u64, word: u32, last: bool) {
        let clocks = 8 >> (word >> 16 & 3);
        let cycles = clocks * timing::divider(self.direct_csr >> 22);
        let delay = if last {
            u64::from(self.direct_csr >> 30).div_ceil(2)
        } else {
            0
        };
        self.timing.direct = Some(timing::Direct {
            end: start.saturating_add(cycles + delay),
            word,
            last,
        });
    }
    pub(crate) fn set_timebase(&mut self, timebase: &DerivedClock) {
        self.timebase.clone_from(timebase);
    }
    pub(crate) fn sync_flash(&mut self, now: u64) {
        self.flash
            .set_time(self.timebase.at(now), crate::timer::SYS_CLK_HZ / 1_000_000);
    }
    pub(crate) fn advance_direct(&mut self, bus: &mut SimpleBus, now: u64) {
        self.request.0 = now;
        while let Some(timing::Direct { end, word, last }) = self.timing.direct {
            if end > now {
                break;
            }
            if !last {
                self.direct_byte(end, word, true);
                continue;
            }
            self.timing.direct = None;
            self.sync_flash(end);
            self.shift_direct(
                word,
                LineLevels::default(),
                bus.flash_array_mut().as_mut_slice(),
            );
            self.start_direct(end);
            self.refresh_read_path();
            self.sync_xip(bus);
        }
    }

    pub fn direct_enabled(&self) -> bool {
        self.direct_csr & 1 != 0
    }

    pub fn direct_rx_available(&self) -> bool {
        !self.rx.is_empty()
    }

    pub fn direct_tx_ready(&self) -> bool {
        self.tx.len() < 4
    }

    pub fn cs0_asserted(&self) -> bool {
        self.direct_csr & 4 != 0
    }

    pub fn xip_blocked(&self) -> bool {
        self.direct_enabled() || self.cs0_asserted()
    }

    pub fn read_path(&self) -> ReadPath {
        self.read_path
    }

    fn refresh_read_path(&mut self) {
        self.read_path = self.classify_read_path();
    }

    fn classify_read_path(&self) -> ReadPath {
        let fmt = self.registers[0x10 / 4];
        let command = self.registers[0x14 / 4];
        if self.xip_blocked()
            || self.flash.powered_down()
            || self.flash.capacity > 0x0100_0000
            || !(0x34..=0x50).step_by(4).enumerate().all(|(i, offset)| {
                self.registers[offset / 4] == (0x0400_0000 | (((i as u32) & 3) << 10))
            })
        {
            return ReadPath::Slow;
        }
        let mode = (command >> 8) as u8;
        let continuous = self.flash.continuous_read();
        let effective_command = if continuous {
            match self.flash.continuous_lanes() {
                2 => 0xbb,
                4 => 0xeb,
                _ => return ReadPath::Slow,
            }
        } else {
            command as u8
        };
        let Some(shape) = ReadFormat::for_command(effective_command) else {
            return ReadPath::Slow;
        };
        let stable_mode = !shape.suffix || ((mode >> 4) & 3 == 2) == continuous;
        if stable_mode
            && (!shape.needs_qe || self.flash.quad_enabled())
            && shape.qmi_format(!continuous) == Some(fmt)
        {
            ReadPath::Plain
        } else {
            ReadPath::Slow
        }
    }

    pub fn read(&mut self, offset: u32) -> u32 {
        match offset {
            0 => {
                let busy = self.direct_enabled()
                    && (self.timing.direct.is_some()
                        || !self.tx.is_empty()
                        || self.timing.done > self.request.0);
                let mut csr = self.direct_csr | (u32::from(busy) << 1);
                if self.tx.is_empty() {
                    csr |= 1 << 11;
                }
                if self.tx.len() >= 4 {
                    csr |= 1 << 10;
                }
                if self.rx.is_empty() {
                    csr |= 1 << 16;
                }
                if self.rx.len() >= 4 {
                    csr |= 1 << 17;
                }
                csr | ((self.rx.len().min(7) as u32) << 18) | (self.tx.len() as u32) << 12
            }
            8 => {
                let word = self.rx.pop_front().unwrap_or(0);
                if self.cache.exact {
                    self.start_direct(self.request.0);
                }
                u32::from(word)
            }
            0x0c..=0x50 if offset.is_multiple_of(4) => self.registers[(offset / 4) as usize],
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, storage: &mut [u8]) {
        self.write_with_lines(offset, value, LineLevels([LineLevel::Floating; 4]), storage);
    }

    pub fn write_with_lines(
        &mut self,
        offset: u32,
        value: u32,
        undriven: LineLevels,
        storage: &mut [u8],
    ) {
        if !self.cache.exact
            && !self.warned_timing
            && match offset {
                0 => (value ^ self.direct_csr) & 0xffc0_0000 != 0,
                0x0c | 0x20 => (value ^ self.registers[(offset / 4) as usize]) & 0xf3ff_f7ff != 0,
                _ => false,
            }
        {
            self.warned_timing = true;
            eprintln!(
                "QMI timing register {offset:#x} changed, use --xip-cache-exact for serial delays"
            );
        }
        match offset {
            0 => {
                if value & 8 == 0
                    && let Some(ram) = &mut self.psram
                {
                    ram.deselect()
                }
                self.direct_csr = value & 0xffc0_00cd;
                self.flash.set_selected(value & 4 != 0, storage);
                if value & 1 == 0 {
                    self.rx.clear();
                    self.timing.direct = None;
                } else if self.cache.exact {
                    self.start_direct(self.request.0);
                } else {
                    while let Some(tx) = self.tx.pop_front() {
                        self.shift_direct(tx, undriven, storage);
                    }
                }
                self.generation = self.generation.wrapping_add(1);
            }
            4 if value >> 16 & 3 == 3 => eprintln!("QMI DIRECT_TX reserved width"),
            4 if self.cache.exact => {
                if self.tx.len() < 4 {
                    self.tx.push_back(value);
                    self.start_direct(self.request.0);
                }
            }
            4 if self.direct_enabled() => self.shift_direct(value, undriven, storage),
            4 if self.tx.len() < 4 => self.tx.push_back(value),
            0x0c..=0x50 if offset.is_multiple_of(4) => {
                let mask = match offset {
                    0x0c | 0x20 => 0xf3ff_f7ff,
                    0x10 | 0x18 | 0x24 | 0x2c => {
                        if value & 0x4000 != 0 || (0..5).any(|i| value >> (i * 2) & 3 == 3) {
                            eprintln!("QMI reserved transfer format {value:#x}");
                        }
                        if value & 0x10000000 != 0 {
                            eprintln!(
                                "QMI DTR requested at register {offset:#x}, attached SDR devices cannot respond"
                            );
                        }
                        0x1007_d3ff
                    }
                    0x14 | 0x1c | 0x28 | 0x30 => 0xffff,
                    _ => 0x07ff0fff,
                };
                self.registers[(offset / 4) as usize] = value & mask;
                self.generation = self.generation.wrapping_add(1);
            }
            _ => {}
        }
        self.refresh_read_path();
    }

    fn shift_direct(&mut self, value: u32, undriven: LineLevels, storage: &mut [u8]) {
        let lanes = match value >> 16 & 3 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => 1,
        };
        let bits = if value & (1 << 18) != 0 { 16 } else { 8 };
        let lines = if lanes == 1 || value & (1 << 19) != 0 {
            LineLevels::default()
        } else {
            undriven
        };
        let auto0 = self.direct_csr & 0x44 == 0x40;
        if auto0 {
            self.flash.set_selected(true, storage);
        }
        let received = if self.direct_csr & 0x88 != 0 && self.direct_csr & 4 == 0 {
            if let Some(ram) = &mut self.psram {
                let mut v = u32::from(ram.shift(value as u8, lanes));
                if bits == 16 {
                    v |= u32::from(ram.shift((value >> 8) as u8, lanes)) << 8;
                }
                v
            } else {
                0xffff
            }
        } else if bits == 16 {
            let first = self.flash.shift(value & 0xff, 8, lanes, lines, storage);
            let second = self
                .flash
                .shift((value >> 8) & 0xff, 8, lanes, lines, storage);
            first | (second << 8)
        } else {
            self.flash.shift(value & 0xff, 8, lanes, lines, storage)
        };
        if auto0 && self.tx.is_empty() {
            self.flash.set_selected(false, storage);
        }
        if self.direct_csr & 0x88 == 0x80
            && self.tx.is_empty()
            && let Some(ram) = &mut self.psram
        {
            ram.deselect();
        }
        if value & (1 << 20) == 0 && self.rx.len() < 4 {
            self.rx.push_back(received as u16);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn flash_header(&mut self, address: u32, index: usize, storage: &mut [u8]) -> Option<u8> {
        let fmt = self.registers[index];
        if fmt & 0x1000_4000 != 0
            || [0, 2, 4, 6, 8]
                .into_iter()
                .any(|shift| fmt >> shift & 3 == 3)
        {
            return None;
        }
        let cmd = self.registers[index + 1];
        let width = |field| match field {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => 1,
        };
        let lines = LineLevels::default();
        self.flash.set_selected(true, storage);
        if fmt & 0x1000 != 0 {
            self.flash
                .shift(cmd & 0xff, 8, width(fmt & 3), lines, storage);
        }
        self.flash.shift(
            address & 0x00ff_ffff,
            24,
            width((fmt >> 2) & 3),
            lines,
            storage,
        );
        if fmt & 0xc000 == 0x8000 {
            self.flash
                .shift(cmd >> 8, 8, width((fmt >> 4) & 3), lines, storage);
        }
        let dummy_bits = ((fmt >> 16) & 7) as u8 * 4;
        if dummy_bits != 0 {
            self.flash
                .shift(0, dummy_bits, width((fmt >> 6) & 3), lines, storage);
        }
        Some(width((fmt >> 8) & 3))
    }
    pub fn xip_read<const N: usize>(&mut self, address: u32, storage: &mut [u8]) -> [u8; N] {
        if self.xip_blocked() {
            return [0xff; N];
        }
        let Some(lanes) = self.flash_header(address, 0x10 / 4, storage) else {
            return [0xff; N];
        };
        let mut out = [0; N];
        for byte in &mut out {
            *byte = self
                .flash
                .shift(0, 8, lanes, LineLevels::default(), storage) as u8;
        }
        self.flash.set_selected(false, storage);
        self.refresh_read_path();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_oversized_restored_direct_fifo() {
        let mut qmi = Qmi::with_flash(FlashChip::winbond(4 * 1024 * 1024));
        let bus = crate::system::Rp2350System::new().bus;
        for _ in 0..5 {
            qmi.rx.push_back(0);
        }
        assert!(qmi.validate_restored(&bus).unwrap_err().contains("FIFO"));
    }
    #[test]
    fn tx_fifo_accepts_command_before_direct_mode_is_enabled() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        q.write(4, 0x0010_0006, &mut data);
        assert_eq!(q.read(0) & (1 << 11), 0);
        q.write(0, 5, &mut data);
        assert!(q.flash.write_enabled());
        assert_ne!(q.read(0) & (1 << 11), 0);
    }

    #[test]
    fn reset_registers_match_qmi_spec() {
        let mut q = Qmi::default();
        assert_eq!(q.read(0), 0x0181_0800);
        assert_eq!(q.read(0x0c), 0x4000_0004);
        assert_eq!(q.read(0x10), 0x1000);
        assert_eq!(q.read(0x14), 0xa003);
        assert_eq!(q.read(0x34), 0x0400_0000);
        assert_eq!(q.read(0x50), 0x0400_0c00);
        assert_eq!(q.read_path(), ReadPath::Plain);
    }

    #[test]
    fn pico2_flash_capacity_matches_its_four_megabyte_array() {
        let q = Qmi::with_flash(FlashChip::winbond(4 * 1024 * 1024));
        assert_eq!(q.flash.capacity, 4 * 1024 * 1024);
        assert_eq!(q.flash.jedec_id, [0xef, 0x40, 0x16]);
    }

    #[test]
    fn direct_fifo_reads_jedec_id_and_status() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        q.write(0, 1 | 4, &mut data);
        q.write(4, 0x9f | (1 << 19) | (1 << 20), &mut data);
        for expected in [0xef, 0x40, 0x15] {
            q.write(4, 1 << 19, &mut data);
            assert_eq!(q.read(8), expected);
        }
        q.write(0, 1, &mut data);
        assert_eq!(q.read(0) & 2, 0);
        assert_ne!(q.read(0) & (1 << 16), 0);
    }

    #[test]
    fn rom_mode_table_classifies_only_proven_reads() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        for (fmt, command, expected) in [
            (0x1000, 0x03, ReadPath::Plain),
            (0x0002_1000, 0x0b, ReadPath::Plain),
            (0x9154, 0x54bb, ReadPath::Plain),
            (0x0004_92a8, 0xa8eb, ReadPath::Slow),
        ] {
            q.write(0x10, fmt, &mut data);
            q.write(0x14, command, &mut data);
            assert_eq!(q.read_path(), expected, "command {command:#x}");
        }
        q.write(0x10, 0x1000, &mut data);
        q.write(0x14, 0xa0eb, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
    }

    #[test]
    fn read_path_agrees_with_spi_nor_for_rom_and_sdk_formats() {
        let cases = [
            (0x1000, 0x03, false, true),
            (0x0002_1000, 0x0b, false, true),
            (0x0004_1100, 0x3b, false, true),
            (0x9154, 0xbb, false, true),
            (0x9154, 0x54bb, false, true),
            (0x0004_92a8, 0xeb, true, true),
            (0x0004_92a8, 0xa8eb, true, false),
            (0x0004_92a8, 0xa0eb, true, false),
            (0x0004_82a8, 0xeb, true, false),
            (0x0003_1000, 0x0b, false, false),
            (0x0001_9154, 0xbb, false, false),
            (0x1000_9154, 0xbb, false, false),
            (0x0008_1000, 0x03, false, true),
            (0x0004_92a8, 0xeb, false, false),
        ];
        for (fmt, command, qe, plain) in cases {
            // QE of this chip starts at zero.
            let mut q = Qmi::with_flash(FlashChip {
                bytes: 2 << 20,
                jedec: [0xc8, 0x40, 21],
            });
            let mut data = vec![0xff; q.flash.capacity];
            for (i, byte) in data.iter_mut().enumerate() {
                *byte = (i as u8).wrapping_mul(73).wrapping_add(19);
            }
            if qe {
                q.write(0, 5, &mut data);
                q.write(4, 0x06 | (1 << 20), &mut data);
                q.write(0, 1, &mut data);
                q.write(0, 5, &mut data);
                for byte in [0x01, 0, 2] {
                    q.write(4, byte | (1 << 20), &mut data);
                }
                q.write(0, 0, &mut data);
            }
            q.write(0x10, fmt, &mut data);
            q.write(0x14, command, &mut data);
            assert_eq!(
                q.read_path() == ReadPath::Plain,
                plain,
                "{fmt:#x} {command:#x} qe={qe}"
            );
            let before = q.flash.continuous_read();
            let actual = q.xip_read::<4>(0x123, &mut data);
            let equivalent = actual == data[0x123..0x127] && q.flash.continuous_read() == before;
            if fmt & !0x0007_d3ff == 0 {
                assert_eq!(equivalent, plain, "{fmt:#x} {command:#x} qe={qe}");
            }
            if plain {
                for address in [0, 1, 0x123, 0xfffd] {
                    let before = q.flash.continuous_read();
                    assert_eq!(
                        q.xip_read::<4>(address, &mut data),
                        data[address as usize..address as usize + 4]
                    );
                    assert_eq!(q.flash.continuous_read(), before);
                }
            }
        }
    }

    #[test]
    fn continuous_read_becomes_plain_only_with_stable_mode_bits() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        data[0x123] = 0x42;
        q.write(0x10, 0x9154, &mut data);
        q.write(0x14, 0xa0bb, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_eq!(q.xip_read::<1>(0x123, &mut data), [0x42]);
        assert!(q.flash.continuous_read());
        assert_eq!(q.read_path(), ReadPath::Slow);
        q.write(0x10, 0x8154, &mut data);
        assert_eq!(q.read_path(), ReadPath::Plain);
        assert_eq!(q.xip_read::<1>(0x123, &mut data), [0x42]);
        assert!(q.flash.continuous_read());
        q.write(0x14, 0x00bb, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
    }

    #[test]
    fn direct_program_and_erase_change_generation() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        let send = |bytes: &[u8], q: &mut Qmi, data: &mut [u8]| {
            q.write(0, 1 | 4, data);
            for &b in bytes {
                q.write(4, u32::from(b) | (1 << 19) | (1 << 20), data);
            }
            q.write(0, 1, data);
        };
        send(&[6], &mut q, &mut data);
        let old = q.generation();
        send(&[2, 0, 0, 0, 0x42], &mut q, &mut data);
        assert_eq!(data[0], 0x42);
        assert!(q.generation() > old);
        send(&[6], &mut q, &mut data);
        send(&[0x20, 0, 0, 0], &mut q, &mut data);
        assert_eq!(data[0], 0xff);
    }

    #[test]
    fn plain_modes_match_spi_transactions() {
        for (command, fmt) in [(0x03, 0x1000), (0x0b, 0x0002_1000)] {
            let mut q = Qmi::default();
            let mut data = vec![0xff; q.flash.capacity];
            for (i, byte) in data.iter_mut().enumerate().take(1024) {
                *byte = (i as u8).wrapping_mul(17);
            }
            q.write(0x10, fmt, &mut data);
            q.write(0x14, 0xa000 | command, &mut data);
            assert_eq!(q.read_path(), ReadPath::Plain);
            for address in [0, 1, 0xff, 0x123] {
                let actual = q.xip_read::<4>(address, &mut data);
                assert_eq!(actual, data[address as usize..address as usize + 4]);
            }
        }
    }

    #[test]
    fn xip_ctrl_has_reset_status_and_stream_state() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        data[..4].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(q.read_xip_ctrl(0, &mut data), 0x83);
        assert_eq!(q.read_xip_ctrl(8, &mut data), 2);
        q.write_xip_ctrl(0x14, 0, &mut data);
        q.write_xip_ctrl(0x18, 3, &mut data);
        assert_eq!(q.read_xip_ctrl(8, &mut data), 4);
        assert_eq!(q.read_xip_ctrl(0x18, &mut data), 1);
        q.write_xip_ctrl(0x18, 0, &mut data);
        assert!(q.stream_ready());
        assert_eq!(q.read_xip_ctrl(0x1c, &mut data), 0x0403_0201);
        assert_eq!(q.read_xip_ctrl(0x18, &mut data), 0);
        assert_eq!(q.read_xip_ctrl(0x1c, &mut data), u32::MAX);
        assert!(!q.stream_ready());
        q.write_xip_ctrl(0, 0x8b, &mut data);
        // §4.4.5. POWER_DOWN disables the cache, leaving QMI accessible.
        assert_eq!(q.read_xip_ctrl(0, &mut data), 0x88);
        assert_eq!(q.read_path(), ReadPath::Plain);
        assert_eq!(q.xip_read::<4>(0, &mut data), [1, 2, 3, 4]);
    }

    #[test]
    fn direct_sixteen_bit_records_shift_low_byte_first() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        q.write(0, 5, &mut data);
        q.write(4, 0x009f | (1 << 18), &mut data);
        q.write(4, 1 << 18, &mut data);
        assert_eq!(q.read(8), 0xef00);
        assert_eq!(q.read(8), 0x1540);
    }

    #[test]
    fn powered_down_flash_is_never_plain() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        q.write(0, 5, &mut data);
        q.write(4, 0xb9 | (1 << 20), &mut data);
        q.write(0, 1, &mut data);
        q.write(0, 0, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
    }

    #[test]
    fn unvalidated_format_parks_xip_until_plain_mode_returns() {
        let mut q = Qmi::default();
        let mut bus = mimop_rp_common::bus::SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
        bus.xip_mut().load(0x1000_0000, &[0x42]);
        q.write_mapped(&mut bus, 0x14, 0xa0ff, LineLevels::default());
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_eq!(bus.xip().size(), 0);
        assert_ne!(q.read_mapped::<1>(&mut bus, 0), [0x42]);
        q.write_mapped(&mut bus, 0x14, 0xa003, LineLevels::default());
        assert_eq!(q.read_path(), ReadPath::Plain);
        assert_eq!(bus.xip().read8(0x1000_0000), Some(0x42));
    }

    #[test]
    fn controller_reset_restores_plain_xip_storage() {
        let mut q = Qmi::with_flash(FlashChip::winbond(4 * 1024 * 1024));
        let mut bus = mimop_rp_common::bus::SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
        q.write_mapped(&mut bus, 0x14, 0xff, LineLevels::default());
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_eq!(bus.xip().size(), 0);
        q.reset_controller(&mut bus);
        assert_eq!(q.read_path(), ReadPath::Plain);
        assert_eq!(bus.xip().size(), q.flash.capacity);
    }

    #[test]
    fn address_translation_uses_sector_base_and_aperture() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        q.write(0x34, 0x0001_0002, &mut data);
        assert_eq!(q.translate_address(0x1234), Some(0x3234));
        assert_eq!(q.translate_address(0x2000), None);
        assert_eq!(q.read_path(), ReadPath::Slow);
    }

    #[test]
    fn rom_dual_and_quad_modes_execute_protocol_transactions() {
        for (fmt, command, quad) in [(0x9154, 0xbb, false), (0x0004_92a8, 0xeb, true)] {
            let mut q = Qmi::default();
            let mut data = vec![0xff; q.flash.capacity];
            data[0x123] = 0x42;
            if quad {
                q.write(0, 5, &mut data);
                q.write(4, 0x06 | (1 << 20), &mut data);
                q.write(0, 1, &mut data);
                q.write(0, 5, &mut data);
                q.write(4, 0x31 | (1 << 20), &mut data);
                q.write(4, 2 | (1 << 20), &mut data);
                q.write(0, 0, &mut data);
            }
            q.write(0x10, fmt, &mut data);
            q.write(0x14, 0xa000 | command, &mut data);
            assert_eq!(q.read_path(), ReadPath::Slow);
            assert_eq!(q.xip_read::<1>(0x123, &mut data), [0x42]);
        }
    }

    #[test]
    fn unsupported_dtr_format_cannot_expose_plain_flash_bytes() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        data[0] = 0x42;
        q.write(0x10, 0x1000_1000, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_ne!(q.xip_read::<1>(0, &mut data), [0x42]);
    }
}

#[test]
fn physical_pin_and_bypass() {
    // RP2350 §4.4.1.3. Pinning does not copy data from downstream.
    let mut q = Qmi::default();
    let mut bus = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    bus.xip_mut().load(0x10000000, &[7]);
    q.maintain(&mut bus, 0x1bffc007);
    assert!(q.write_cache_ram(0x13ffc000, [21]));
    q.maintain(&mut bus, 0x18000007);
    assert_eq!(q.read_alias::<1>(&mut bus, 0x10000000), Some([21]));
    assert_eq!(q.read_alias::<1>(&mut bus, 0x14000000), Some([7]));
    assert_eq!(q.read_alias::<1>(&mut bus, 0x13ffc000), None);
    q.maintain(&mut bus, 0x18000002);
    assert_eq!(bus.xip().read8(0x10000000), Some(7));
}

#[test]
fn psram_qpi_write_back() {
    // RP2350 §4.4.1.1 and §12.14. DIRECT_CSR selects CS1 for QPI entry.
    let mut q = Qmi::default();
    q.attach_psram().unwrap();
    let mut bus = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    for (reg, value) in [
        (0, 9),
        (4, 0x100035),
        (0, 0),
        (0x20, 0x40000004),
        (0x24, 0x612aa),
        (0x28, 0xeb),
        (0x2c, 0x12aa),
        (0x30, 0x38),
    ] {
        q.write_mapped(&mut bus, reg, value, LineLevels::default());
    }
    q.write_xip_ctrl_mapped(&mut bus, 0, 0x883);
    let a = 0x11000000;
    let before = q.read_alias::<1>(&mut bus, 0x15000000).unwrap();
    assert!(q.write_cache_ram(a, [42]));
    assert_eq!(q.read_alias::<1>(&mut bus, a), Some([42]));
    assert_eq!(q.read_alias::<1>(&mut bus, 0x15000000), Some(before));
    q.maintain(&mut bus, 0x19000003);
    assert_eq!(q.read_alias::<1>(&mut bus, 0x15000000), Some([42]));
    assert!(q.write_cache_ram(a, [99]));
    q.maintain(&mut bus, 0x19000002);
    assert_eq!(q.read_alias::<1>(&mut bus, a), Some([42]));
}

#[test]
fn exact_counters_include_bypass() {
    // RP2350 §4.4.5. CTR_ACC includes uncached accesses, CTR_HIT excludes them.
    let mut q = Qmi::default();
    let mut bus = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    q.configure_cache(&mut bus, true, false);
    for a in [0x10000000, 0x10000004, 0x14000000] {
        assert!(q.read_alias::<4>(&mut bus, a).is_some());
    }
    assert_eq!(q.read_xip_ctrl_mapped(&mut bus, 12), 1);
    assert_eq!(q.read_xip_ctrl_mapped(&mut bus, 16), 3);
    q.write_xip_ctrl_mapped(&mut bus, 12, 42);
    assert_eq!(q.read_xip_ctrl_mapped(&mut bus, 12), 0);
}

/// RP2350 D.10.1. Only a dirty set/way clean corrupts the tag.
#[test]
fn e11_retags_after_writeback() {
    for enabled in [true, false] {
        let mut q = Qmi {
            e11: enabled,
            ..Qmi::default()
        };
        q.attach_psram().unwrap();
        let mut bus = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
        q.write_xip_ctrl_mapped(&mut bus, 0, 0x883);
        assert!(q.write_cache_ram(0x11000000, [42]));
        q.maintain(&mut bus, 0x18000001);
        assert_eq!(q.read_alias::<1>(&mut bus, 0x15000000), Some([42]));
        assert_eq!(
            q.read_alias::<1>(&mut bus, 0x10000000),
            Some([if enabled { 42 } else { 0 }])
        );
    }
}

/// RP2350 §12.14. Both timing and format banks have reserved fields.
#[test]
fn both_window_masks() {
    let mut q = Qmi::default();
    for base in [12, 32] {
        for (i, mask) in [0xf3fff7ff, 0x1007d3ff, 0xffff, 0x1007d3ff, 0xffff]
            .into_iter()
            .enumerate()
        {
            let reg = base + i as u32 * 4;
            q.write(reg, u32::MAX, &mut []);
            assert_eq!(q.read(reg), mask);
        }
    }
}

#[test]
fn exact_write_allocation() {
    // RP2350 §4.4.5. Read-only writes allocate as reads, including on M1.
    let mut q = Qmi::default();
    let mut bus = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    q.attach_psram().unwrap();
    q.configure_cache(&mut bus, true, false);
    assert!(q.write_alias(&mut bus, 0x10000000, [1]));
    assert_eq!(q.read_alias::<1>(&mut bus, 0x10000000), Some([0]));
    q.write_xip_ctrl_mapped(&mut bus, 0, 0x883);
    assert!(q.write_alias(&mut bus, 0x11000008, [2]));
    assert!(q.write_alias(&mut bus, 0x11000009, [3]));
    assert_eq!(q.read_alias::<2>(&mut bus, 0x11000008), Some([2, 3]));
    assert_eq!(q.read_xip_ctrl_mapped(&mut bus, 12), 3);
    assert_eq!(q.read_xip_ctrl_mapped(&mut bus, 16), 5);
}

/// RP2350 §12.14 DIRECT_CSR. A quad 16-bit frame takes four clocks.
#[test]
fn direct_busy_restore() {
    let mut q = Qmi::default();
    let mut b = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    q.configure_cache(&mut b, true, false);
    q.write_mapped(&mut b, 0, 5 | 6 << 22, LineLevels::default());
    q.write_mapped(&mut b, 4, 6 << 16, LineLevels::default());
    assert_eq!(q.read(0) & 2, 2);
    q.advance_direct(&mut b, 23);
    assert!(!q.direct_rx_available());
    let mut q: Qmi = postcard::from_bytes(&postcard::to_allocvec(&q).unwrap()).unwrap();
    q.advance_direct(&mut b, 24);
    assert_eq!(q.read(0) & 2, 0);
    assert!(q.direct_rx_available());
}

/// RP2350 §§4.4.1, 12.14. WRITABLE_M0 permits dirty allocation and WCMD writeback.
#[test]
fn writable_flash_clean() {
    let mut q = Qmi::default();
    let mut b = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    b.xip_mut().load(0x10000000, &[0xff; 8]);
    q.write_xip_ctrl_mapped(&mut b, 0, 0x483);
    assert!(q.write_alias(&mut b, 0x10000003, [0x55]));
    assert_eq!(q.read_alias::<1>(&mut b, 0x10000003), Some([0x55]));
    assert_eq!(q.read_alias::<1>(&mut b, 0x14000003), Some([0xff]));
    for (off, v) in [(0, 5), (4, 6), (0, 0)] {
        q.write_mapped(&mut b, off, v, LineLevels::default());
    }
    q.maintain(&mut b, 0x18000003);
    assert_eq!(
        &q.plain_bytes(&b)[..8],
        &[255, 255, 255, 85, 255, 255, 255, 255]
    );
}

/// RP2350 Table 1416. A translated virtual address need not fit the device's physical span.
#[test]
fn translated_high_window() {
    let mut q = Qmi::default();
    let mut b = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    b.xip_mut().load(0x10000000, &[42; 8]);
    q.write_mapped(&mut b, 0x40, 0x0000_0000, LineLevels::default());
    assert!(q.probe_xip(0x10c00000, 4, false, false));
    assert_eq!(q.read_alias::<1>(&mut b, 0x10c00000), Some([42]));
    assert_eq!(q.read_alias::<1>(&mut b, 0x10c01000), None);
}

/// RP2350 Table 1403. The divider is sampled for each byte and BUSY includes RX backpressure.
#[test]
fn direct_byte_divider_and_backpressure() {
    let mut q = Qmi::default();
    let mut b = SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
    q.configure_cache(&mut b, true, false);
    q.write_mapped(&mut b, 0, 5 | 4 << 22, LineLevels::default());
    q.write_mapped(&mut b, 4, 1 << 18 | 0x9f, LineLevels::default());
    q.advance_direct(&mut b, 24);
    q.write_mapped(&mut b, 0, 5 | 2 << 22, LineLevels::default());
    q.advance_direct(&mut b, 47);
    assert!(!q.direct_rx_available());
    q.advance_direct(&mut b, 48);
    assert!(q.direct_rx_available());
    for _ in 0..4 {
        q.write_mapped(&mut b, 4, 0, LineLevels::default());
    }
    q.advance_direct(&mut b, 128);
    assert_eq!(q.read(0) & 0x20002, 0x20002);
    q.read(8);
    q.advance_direct(&mut b, 144);
    assert_eq!(q.read(0) & 2, 0);
}
