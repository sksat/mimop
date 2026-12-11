//! RP2350 QMI and its external SPI NOR connection (datasheet §12.14).
//!
//! Plain access is valid only for 03h serial or 0Bh fast read with identity
//! ATRANS and no continuous-read state. Dual/quad, EBh continuous read, DTR,
//! and nonidentity translated windows execute each access through the SPI NOR
//! model. This is correct but slow for firmware that switches QMI to quad mode.

use essiun_peripheral_ip::spi_nor::{LineLevel, LineLevels, SpiNor};
use essiun_rp_common::bus::SimpleBus;
use essiun_rp_common::memory::FlatMemory;
use std::collections::VecDeque;

pub const BASE: u32 = 0x400d_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadPath {
    Plain,
    Slow,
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
    parked_flash: Option<FlatMemory>,
    cache_ram: FlatMemory,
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
            flash: SpiNor::default(),
            direct_csr: 0x0180_0000,
            registers,
            rx: VecDeque::new(),
            tx: VecDeque::new(),
            generation: 0,
            xip_ctrl: 0x83,
            stream_addr: 0,
            stream_ctr: 0,
            parked_flash: None,
            cache_ram: FlatMemory::new(0x13ff_c000, 0x4000, false),
        }
    }
}

impl Qmi {
    pub(crate) fn validate_restored(&self, bus: &SimpleBus) -> Result<(), String> {
        if self.rx.len() > 4 || self.tx.len() > 4 {
            return Err("QMI direct FIFO level exceeds four entries".into());
        }
        let storage_valid = match &self.parked_flash {
            Some(flash) => {
                flash.base() == 0x1000_0000
                    && flash.size() == self.flash.capacity
                    && flash.is_read_only()
                    && bus.xip().size() == 0
            }
            None => bus.xip().size() == self.flash.capacity,
        };
        if !storage_valid
            || self.cache_ram.base() != 0x13ff_c000
            || self.cache_ram.size() != 0x4000
            || self.cache_ram.is_read_only()
        {
            return Err("QMI flash or cache geometry is invalid".into());
        }
        Ok(())
    }

    pub fn reset_controller(&mut self) {
        let flash = std::mem::take(&mut self.flash);
        let parked_flash = self.parked_flash.take();
        let generation = self.generation.wrapping_add(1);
        *self = Self::with_capacity(flash.capacity);
        self.flash = flash;
        self.parked_flash = parked_flash;
        self.generation = generation;
    }

    pub fn read_cache_ram<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        let offset = address.checked_sub(0x13ff_c000)? as usize;
        self.cache_ram
            .as_slice()
            .get(offset..offset.checked_add(N)?)?
            .try_into()
            .ok()
    }

    pub fn write_cache_ram<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> bool {
        let Some(offset) = address.checked_sub(0x13ff_c000).map(|v| v as usize) else {
            return false;
        };
        let Some(end) = offset.checked_add(N) else {
            return false;
        };
        let Some(dst) = self.cache_ram.as_mut_slice().get_mut(offset..end) else {
            return false;
        };
        dst.copy_from_slice(&bytes);
        true
    }
    pub fn with_capacity(bytes: usize) -> Self {
        let mut qmi = Self::default();
        qmi.flash.capacity = bytes;
        qmi.flash.jedec_id[2] = bytes.trailing_zeros() as u8;
        qmi
    }

    pub fn flash_size(&self, bus: &SimpleBus) -> usize {
        self.parked_flash
            .as_ref()
            .unwrap_or_else(|| bus.xip())
            .size()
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

    pub fn plain_bytes<'a>(&'a self, bus: &'a SimpleBus) -> &'a [u8] {
        self.parked_flash
            .as_ref()
            .unwrap_or_else(|| bus.xip())
            .as_slice()
    }

    pub fn write_mapped(
        &mut self,
        bus: &mut SimpleBus,
        offset: u32,
        value: u32,
        lines: LineLevels,
    ) {
        if let Some(mut flash) = self.parked_flash.take() {
            self.write_with_lines(offset, value, lines, flash.as_mut_slice());
            self.parked_flash = Some(flash);
        } else {
            self.write_with_lines(offset, value, lines, bus.xip_mut().as_mut_slice());
        }
        self.sync_xip(bus);
    }

    pub fn read_mapped(&mut self, bus: &mut SimpleBus, address: u32, count: usize) -> Vec<u8> {
        let out = if let Some(mut flash) = self.parked_flash.take() {
            let out = self.xip_read(address, count, flash.as_mut_slice());
            self.parked_flash = Some(flash);
            out
        } else {
            self.xip_read(address, count, bus.xip_mut().as_mut_slice())
        };
        self.sync_xip(bus);
        out
    }

    pub fn read_xip_ctrl_mapped(&mut self, bus: &mut SimpleBus, offset: u32) -> u32 {
        let value = if let Some(mut flash) = self.parked_flash.take() {
            let value = self.read_xip_ctrl(offset, flash.as_mut_slice());
            self.parked_flash = Some(flash);
            value
        } else {
            self.read_xip_ctrl(offset, bus.xip_mut().as_mut_slice())
        };
        self.sync_xip(bus);
        value
    }

    pub fn write_xip_ctrl_mapped(&mut self, bus: &mut SimpleBus, offset: u32, value: u32) {
        self.write_xip_ctrl(offset, value, &mut []);
        self.sync_xip(bus);
    }

    fn sync_xip(&mut self, bus: &mut SimpleBus) {
        if self.read_path() == ReadPath::Plain {
            if let Some(flash) = self.parked_flash.take() {
                *bus.xip_mut() = flash;
            }
        } else if self.parked_flash.is_none() {
            self.parked_flash = Some(std::mem::replace(
                bus.xip_mut(),
                FlatMemory::new(0x1000_0000, 0, true),
            ));
        }
    }

    pub fn read_xip_ctrl(&mut self, offset: u32, storage: &mut [u8]) -> u32 {
        match offset {
            0 => self.xip_ctrl,
            8 => {
                if self.stream_ctr == 0 {
                    2
                } else {
                    0
                }
            }
            0x14 => self.stream_addr,
            0x18 => self.stream_ctr,
            0x1c if self.stream_ctr != 0 => {
                let bytes = self.xip_read(self.stream_addr, 4, storage);
                self.stream_addr = self.stream_addr.wrapping_add(4);
                self.stream_ctr -= 1;
                u32::from_le_bytes(bytes.try_into().unwrap())
            }
            _ => 0,
        }
    }

    pub fn write_xip_ctrl(&mut self, offset: u32, value: u32, _storage: &mut [u8]) {
        match offset {
            0 => {
                self.xip_ctrl = value & 0xffb;
                self.generation = self.generation.wrapping_add(1);
            }
            0x14 => self.stream_addr = value & !3,
            0x18 => self.stream_ctr = value & 0x003f_ffff,
            _ => {}
        }
    }

    pub fn cache_maintenance(&mut self) {
        // The cache is not modelled; instruction bytes are read live.
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn generation(&self) -> u64 {
        self.generation
            .wrapping_add(self.flash.modification_generation())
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
        let fmt = self.registers[0x10 / 4];
        let command = self.registers[0x14 / 4] as u8;
        if self.xip_blocked()
            || self.flash.continuous_read()
            || self.flash.powered_down()
            || self.xip_ctrl & 8 != 0
        {
            return ReadPath::Slow;
        }
        let ordinary = fmt & 0x1000 != 0
            && fmt & !0x0007_0000 == 0x1000
            && (0x34..=0x50).step_by(4).enumerate().all(|(i, offset)| {
                self.registers[offset / 4] == (0x0400_0000 | (((i as u32) & 3) << 10))
            });
        if ordinary
            && ((command == 3 && fmt >> 16 & 7 == 0) || (command == 0x0b && fmt >> 16 & 7 == 2))
        {
            ReadPath::Plain
        } else {
            ReadPath::Slow
        }
    }

    pub fn read(&mut self, offset: u32) -> u32 {
        match offset {
            0 => {
                let mut csr = self.direct_csr;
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
                csr | ((self.rx.len().min(7) as u32) << 18)
            }
            8 => u32::from(self.rx.pop_front().unwrap_or(0)),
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
        match offset {
            0 => {
                self.direct_csr = value & 0xffc0_00cd;
                self.flash.set_selected(value & 4 != 0, storage);
                if value & 1 == 0 {
                    self.rx.clear();
                } else {
                    while let Some(tx) = self.tx.pop_front() {
                        self.shift_direct(tx, undriven, storage);
                    }
                }
                self.generation = self.generation.wrapping_add(1);
            }
            4 if self.direct_enabled() => self.shift_direct(value, undriven, storage),
            4 if self.tx.len() < 4 => self.tx.push_back(value),
            0x0c..=0x50 if offset.is_multiple_of(4) => {
                self.registers[(offset / 4) as usize] = value;
                self.generation = self.generation.wrapping_add(1);
            }
            _ => {}
        }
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
        let received = if bits == 16 {
            let first = self.flash.shift(value & 0xff, 8, lanes, lines, storage);
            let second = self
                .flash
                .shift((value >> 8) & 0xff, 8, lanes, lines, storage);
            first | (second << 8)
        } else {
            self.flash.shift(value & 0xff, 8, lanes, lines, storage)
        };
        if value & (1 << 20) == 0 && self.rx.len() < 4 {
            self.rx.push_back(received as u16);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn xip_read(&mut self, address: u32, count: usize, storage: &mut [u8]) -> Vec<u8> {
        if self.xip_blocked() || self.xip_ctrl & 8 != 0 {
            return vec![0xff; count];
        }
        let fmt = self.registers[0x10 / 4];
        if fmt & 0x1000_0000 != 0
            || [0, 2, 4, 6, 8]
                .into_iter()
                .any(|shift| fmt >> shift & 3 == 3)
        {
            return vec![0xff; count];
        }
        let cmd = self.registers[0x14 / 4];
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
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(
                self.flash
                    .shift(0, 8, width((fmt >> 8) & 3), lines, storage) as u8,
            );
        }
        self.flash.set_selected(false, storage);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_oversized_restored_direct_fifo() {
        let mut qmi = Qmi::with_capacity(4 * 1024 * 1024);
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
        let q = Qmi::with_capacity(4 * 1024 * 1024);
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
            (0x9154, 0xbb, ReadPath::Slow),
            (0x0004_92a8, 0xeb, ReadPath::Slow),
        ] {
            q.write(0x10, fmt, &mut data);
            q.write(0x14, 0xa000 | command, &mut data);
            assert_eq!(q.read_path(), expected, "command {command:#x}");
        }
        q.write(0x10, 0x1000, &mut data);
        q.write(0x14, 0xa0eb, &mut data);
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
                let actual = q.xip_read(address, 4, &mut data);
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
        q.write_xip_ctrl(0x18, 1, &mut data);
        assert_eq!(q.read_xip_ctrl(0x1c, &mut data), 0x0403_0201);
        assert_eq!(q.read_xip_ctrl(0x18, &mut data), 0);
        q.write_xip_ctrl(0, 0x8b, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_eq!(q.xip_read(0, 4, &mut data), vec![0xff; 4]);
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
        let mut bus = essiun_rp_common::bus::SimpleBus::with_map(&crate::system::RP2350_MEMORY_MAP);
        bus.xip_mut().load(0x1000_0000, &[0x42]);
        q.write_mapped(&mut bus, 0x14, 0xa0ff, LineLevels::default());
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_eq!(bus.xip().size(), 0);
        assert_ne!(q.read_mapped(&mut bus, 0, 1), vec![0x42]);
        q.write_mapped(&mut bus, 0x14, 0xa003, LineLevels::default());
        assert_eq!(q.read_path(), ReadPath::Plain);
        assert_eq!(bus.xip().read8(0x1000_0000), Some(0x42));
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
            assert_eq!(q.xip_read(0x123, 1, &mut data), vec![0x42]);
        }
    }

    #[test]
    fn unsupported_dtr_format_cannot_expose_plain_flash_bytes() {
        let mut q = Qmi::default();
        let mut data = vec![0xff; q.flash.capacity];
        data[0] = 0x42;
        q.write(0x10, 0x1000_1000, &mut data);
        assert_eq!(q.read_path(), ReadPath::Slow);
        assert_ne!(q.xip_read(0, 1, &mut data), vec![0x42]);
    }
}
