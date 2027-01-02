//! RP2040 DW_apb_ssi master model (datasheet §4.10.13).
//!
//! Modelled deviations: CPOL/CPHA and DMA handshakes do not alter bit timing;
//! odd BAUDR values are rounded down to an even divisor, zero stops SCLK.
//! Configuration writes while enabled are ignored. An undriven lane resolves low.
//! XIP readiness assumes the caller has released any external CS override.

use mimop::components::spi_nor::{LineLevels, SpiNor};
use std::collections::VecDeque;

pub const CTRLR0: u32 = 0x00;
pub const CTRLR1: u32 = 0x04;
pub const SSIENR: u32 = 0x08;
pub const SER: u32 = 0x10;
pub const BAUDR: u32 = 0x14;
pub const TXFLR: u32 = 0x20;
pub const RXFLR: u32 = 0x24;
pub const SR: u32 = 0x28;
pub const RISR: u32 = 0x34;
pub const DR0: u32 = 0x60;
pub const SPI_CTRLR0: u32 = 0xf4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XipReadiness {
    Ready,
    Disabled,
    ClockDisabled,
    SlaveNotSelected,
    Busy,
    WrongMode,
    WrongCommand,
    WrongAddress,
    WrongWaitCycles,
    ContinuousModeRequired,
    WrongFrameFormat,
    QuadNotEnabled,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Action {
    Standard(u32),
    EnhancedHeader(u32, u64),
    EnhancedData,
    Transmit(u32),
    ReceiveOnly,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Pending {
    end: u64,
    action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DwApbSsi {
    #[serde(with = "regs_serde")]
    regs: [u32; 64],
    tx: VecDeque<u32>,
    rx: VecDeque<u32>,
    pending: Option<Pending>,
    ss_low: bool,
    cs_override: Option<bool>,
    receive_left: u32,
    enhanced_started: bool,
    irq_latched: u32,
    // Diagnostic count; it cannot affect subsequent transfers.
    #[serde(skip)]
    pub unsupported_config_count: u64,
}

mod regs_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(regs: &[u32; 64], serializer: S) -> Result<S::Ok, S::Error> {
        regs.as_slice().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u32; 64], D::Error> {
        let regs = Vec::<u32>::deserialize(deserializer)?;
        regs.try_into()
            .map_err(|v: Vec<u32>| serde::de::Error::invalid_length(v.len(), &"64 SSI registers"))
    }
}

impl DwApbSsi {
    pub fn validate_restored(&self) -> Result<(), &'static str> {
        if self.tx.len() > 16 || self.rx.len() > 16 {
            return Err("SSI FIFO depth");
        }
        Ok(())
    }
}
impl Default for DwApbSsi {
    fn default() -> Self {
        let mut regs = [0; 64];
        regs[(SPI_CTRLR0 / 4) as usize] = 0x0300_0000;
        Self {
            regs,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
            pending: None,
            ss_low: false,
            cs_override: None,
            receive_left: 0,
            enhanced_started: false,
            irq_latched: 0,
            unsupported_config_count: 0,
        }
    }
}
impl DwApbSsi {
    pub fn chip_reset(&mut self, flash: &mut SpiNor, storage: &mut [u8]) {
        self.cs_override = None;
        self.drive_cs(false, flash, storage);
        *self = Self::default();
    }
    pub fn own_ss_low(&self) -> bool {
        self.ss_low
    }
    pub fn next_event_tick(&self) -> Option<u64> {
        self.pending.as_ref().map(|p| p.end)
    }
    /// Override CS with a selected level: Some(true) forces low, Some(false)
    /// forces high, and None uses the controller's SS output.
    pub fn set_cs_override(
        &mut self,
        selected: Option<bool>,
        now: u64,
        flash: &mut SpiNor,
        storage: &mut [u8],
        lines: LineLevels,
    ) {
        self.advance(now, flash, storage, lines);
        self.cs_override = selected;
        self.drive_cs(self.ss_low, flash, storage);
    }
    fn drive_cs(&mut self, own_low: bool, flash: &mut SpiNor, storage: &mut [u8]) {
        self.ss_low = own_low;
        flash.set_selected(self.cs_override.unwrap_or(own_low), storage);
    }
    fn frame_bits(&self) -> u8 {
        (((self.regs[0] >> 16) & 31) + 1) as u8
    }
    fn tmod(&self) -> u32 {
        (self.regs[0] >> 8) & 3
    }
    fn lanes(&self) -> u8 {
        match (self.regs[0] >> 21) & 3 {
            1 => 2,
            2 => 4,
            _ => 1,
        }
    }
    fn divisor(&self) -> u64 {
        u64::from(self.regs[(BAUDR / 4) as usize] & 0xfffe)
    }
    fn enabled(&self) -> bool {
        self.regs[(SSIENR / 4) as usize] & 1 != 0
    }
    fn push_rx(&mut self, value: u32) {
        if self.rx.len() == 16 {
            self.irq_latched |= 1 << 3;
        } else {
            self.rx.push_back(value);
        }
    }
    fn raw_irq(&self) -> u32 {
        if !self.enabled() {
            return self.irq_latched;
        }
        self.irq_latched
            | u32::from(self.tx.len() <= self.regs[0x18 / 4] as usize)
            | (u32::from(self.rx.len() > self.regs[0x1c / 4] as usize) << 4)
    }
    fn sr(&self) -> u32 {
        if !self.enabled() {
            return 0;
        }
        u32::from(self.pending.is_some() || self.ss_low)
            | (u32::from(self.tx.len() < 16) << 1)
            | (u32::from(self.tx.is_empty()) << 2)
            | (u32::from(!self.rx.is_empty()) << 3)
            | (u32::from(self.rx.len() == 16) << 4)
    }
    pub fn read_reg(
        &mut self,
        offset: u32,
        now: u64,
        flash: &mut SpiNor,
        storage: &mut [u8],
        lines: LineLevels,
    ) -> u32 {
        self.advance(now, flash, storage, lines);
        if (0x60..=0xec).contains(&offset) && offset.is_multiple_of(4) {
            return self.rx.pop_front().unwrap_or_else(|| {
                self.irq_latched |= 1 << 2;
                0
            });
        }
        let value = self.peek_reg(offset);
        match offset {
            0x38 => self.irq_latched &= !2,
            0x3c => self.irq_latched &= !8,
            0x40 => self.irq_latched &= !4,
            0x44 => self.irq_latched &= !32,
            0x48 => self.irq_latched = 0,
            _ => {}
        }
        value
    }
    /// Inspect state from the last CPU-side SSI access without advancing transfers.
    pub fn peek_reg(&self, offset: u32) -> u32 {
        if (0x60..=0xec).contains(&offset) && offset.is_multiple_of(4) {
            return self.rx.front().copied().unwrap_or(0);
        }
        match offset {
            TXFLR => self.tx.len() as u32,
            RXFLR => self.rx.len() as u32,
            SR => self.sr(),
            RISR => self.raw_irq(),
            0x30 => self.raw_irq() & self.regs[0x2c / 4],
            0x38 => self.irq_latched & 2,
            0x3c => self.irq_latched & 8,
            0x40 => self.irq_latched & 4,
            0x44 => self.irq_latched & 32,
            0x48 => self.irq_latched,
            0x58 => 0x5153_5049,
            0x5c => 0x3430_312a,
            _ if offset < 0x100 && offset.is_multiple_of(4) => self.regs[(offset / 4) as usize],
            _ => 0,
        }
    }
    pub fn write_reg(
        &mut self,
        offset: u32,
        value: u32,
        now: u64,
        flash: &mut SpiNor,
        storage: &mut [u8],
        lines: LineLevels,
    ) {
        self.advance(now, flash, storage, lines);
        if (0x60..=0xec).contains(&offset) && offset.is_multiple_of(4) {
            if self.enabled() {
                if self.tx.len() < 16 {
                    self.tx.push_back(value);
                    if self.tmod() == 2 {
                        self.receive_left = (self.regs[1] & 0xffff) + 1;
                    }
                } else {
                    self.irq_latched |= 2;
                }
                self.start(now, flash, storage);
            }
            return;
        }
        if offset == SSIENR {
            self.regs[2] = value & 1;
            if value & 1 == 0 {
                self.tx.clear();
                self.rx.clear();
                self.pending = None;
                self.receive_left = 0;
                self.enhanced_started = false;
                self.drive_cs(false, flash, storage);
            } else {
                self.start(now, flash, storage);
            }
            return;
        }
        if offset == SER {
            self.regs[4] = value & 1;
            if value & 1 == 0 && self.pending.is_none() {
                self.drive_cs(false, flash, storage);
            } else {
                self.start(now, flash, storage);
            }
            return;
        }
        if offset >= 0x100 || !offset.is_multiple_of(4) {
            return;
        }
        if matches!(
            offset,
            CTRLR0 | CTRLR1 | 0x0c | BAUDR | SPI_CTRLR0 | 0xf0 | 0xf8
        ) && self.enabled()
        {
            return;
        }
        if matches!(offset, TXFLR | RXFLR | SR | RISR | 0x30 | 0x58 | 0x5c) {
            return;
        }
        let mask = match offset {
            CTRLR0 => 0x017f_ffff,
            CTRLR1 => 0xffff,
            BAUDR => 0xffff,
            0x18 | 0x1c | 0x50 | 0x54 => 0xff,
            0x2c => 0x3f,
            0x4c => 3,
            SPI_CTRLR0 => 0xff07_fb3f,
            0xf0 | 0xf8 => 0xff,
            _ => u32::MAX,
        };
        self.regs[(offset / 4) as usize] = value & mask;
    }
    fn reject_format(&mut self) {
        if self.unsupported_config_count == 0 {
            eprintln!(
                "unsupported SSI format CTRLR0={:#x} SPI_CTRLR0={:#x}",
                self.regs[0],
                self.regs[(SPI_CTRLR0 / 4) as usize]
            );
        }
        self.unsupported_config_count = self.unsupported_config_count.saturating_add(1);
    }

    fn start(&mut self, now: u64, flash: &mut SpiNor, storage: &mut [u8]) {
        if self.pending.is_some() || !self.enabled() || self.regs[4] & 1 == 0 || self.divisor() == 0
        {
            return;
        }
        let lanes = self.lanes();
        let tmod = self.tmod();
        let bits = self.frame_bits();
        if (self.regs[0] >> 21) & 3 == 3 || !bits.is_multiple_of(lanes) {
            self.reject_format();
            return;
        }
        let action = if lanes > 1 {
            if tmod == 0 {
                self.reject_format();
                return;
            }
            if !self.enhanced_started {
                let spi = self.regs[(SPI_CTRLR0 / 4) as usize];
                let inst = (spi >> 8) & 3;
                let addr_bits = ((spi >> 2) & 15) * 4;
                if spi & 3 == 3 || (spi >> 16) & 7 != 0 {
                    self.reject_format();
                    return;
                }
                let needed = usize::from(inst != 0) + addr_bits.div_ceil(32) as usize;
                if needed == 0 {
                    if tmod == 1 || (spi >> 11) & 31 == 0 {
                        self.reject_format();
                        return;
                    }
                    if self.tx.pop_front().is_none() {
                        return;
                    }
                } else if self.tx.len() < needed {
                    return;
                }
                let instruction = if inst != 0 {
                    self.tx.pop_front().unwrap_or(0)
                } else {
                    0
                };
                let mut address = 0u64;
                for _ in 0..addr_bits.div_ceil(32) {
                    address = (address << 32) | u64::from(self.tx.pop_front().unwrap());
                }
                self.enhanced_started = true;
                self.receive_left = (self.regs[1] & 0xffff) + 1;
                Action::EnhancedHeader(instruction, address)
            } else if tmod == 1 {
                let Some(word) = self.tx.pop_front() else {
                    return;
                };
                Action::Transmit(word)
            } else if self.receive_left > 0 {
                Action::EnhancedData
            } else {
                return;
            }
        } else if tmod == 2 {
            if self.receive_left == 0 {
                return;
            }
            self.tx.pop_front();
            Action::ReceiveOnly
        } else if let Some(word) = self.tx.pop_front() {
            Action::Standard(word)
        } else if tmod == 3 && self.enhanced_started && self.receive_left > 0 {
            Action::ReceiveOnly
        } else {
            return;
        };
        let clocks = match action {
            Action::Standard(_) | Action::ReceiveOnly => u64::from(bits),
            Action::EnhancedHeader(_, _) => {
                let spi = self.regs[(SPI_CTRLR0 / 4) as usize];
                let instruction_bits = match (spi >> 8) & 3 {
                    1 => 4,
                    2 => 8,
                    3 => 16,
                    _ => 0,
                };
                let instr_lanes = if spi & 3 == 2 { lanes } else { 1 };
                let addr_lanes = if spi & 3 == 0 { 1 } else { lanes };
                u64::from(
                    u32::from(instruction_bits / instr_lanes)
                        + (((spi >> 2) & 15) * 4) / u32::from(addr_lanes)
                        + if tmod == 1 { 0 } else { (spi >> 11) & 31 },
                )
            }
            Action::EnhancedData | Action::Transmit(_) => u64::from(bits / lanes),
        };
        self.drive_cs(true, flash, storage);
        self.pending = Some(Pending {
            end: now.saturating_add(clocks * self.divisor()),
            action,
        });
    }
    pub fn advance(&mut self, now: u64, flash: &mut SpiNor, storage: &mut [u8], lines: LineLevels) {
        while let Some(pending) = self.pending.clone() {
            if pending.end > now {
                break;
            }
            self.pending = None;
            let bits = self.frame_bits();
            match pending.action {
                Action::Standard(word) => {
                    let result = flash.shift(word, bits, 1, lines, storage);
                    if self.tmod() == 0 {
                        self.push_rx(result);
                    }
                    if self.tmod() == 3 && self.tx.is_empty() {
                        self.enhanced_started = true;
                        self.receive_left = (self.regs[1] & 0xffff) + 1;
                    }
                }
                Action::ReceiveOnly => {
                    let result = flash.shift(0, bits, 1, lines, storage);
                    self.push_rx(result);
                    self.receive_left = self.receive_left.saturating_sub(1);
                }
                Action::EnhancedHeader(instruction, address) => {
                    let spi = self.regs[(SPI_CTRLR0 / 4) as usize];
                    let inst_bits = match (spi >> 8) & 3 {
                        1 => 4,
                        2 => 8,
                        3 => 16,
                        _ => 0,
                    };
                    let instr_lanes = if spi & 3 == 2 { self.lanes() } else { 1 };
                    let addr_lanes = if spi & 3 == 0 { 1 } else { self.lanes() };
                    if inst_bits != 0 {
                        flash.shift(instruction, inst_bits, instr_lanes, lines, storage);
                    }
                    let addr_bits = (((spi >> 2) & 15) * 4) as u8;
                    if addr_bits != 0 {
                        if addr_bits > 32 {
                            flash.shift(
                                (address >> 32) as u32,
                                addr_bits - 32,
                                addr_lanes,
                                lines,
                                storage,
                            );
                        }
                        flash.shift(
                            address as u32,
                            addr_bits.min(32),
                            addr_lanes,
                            lines,
                            storage,
                        );
                    }
                    let wait = (((spi >> 11) & 31) as u8) * self.lanes();
                    if wait != 0 && self.tmod() != 1 {
                        flash.shift(0, wait, self.lanes(), lines, storage);
                    }
                }
                Action::Transmit(word) => {
                    flash.shift(word, bits, self.lanes(), lines, storage);
                }
                Action::EnhancedData => {
                    let result = flash.shift(0, bits, self.lanes(), lines, storage);
                    self.push_rx(result);
                    self.receive_left -= 1;
                }
            }
            self.start(pending.end, flash, storage);
            if self.pending.is_none() {
                self.drive_cs(false, flash, storage);
                self.enhanced_started = false;
            }
        }
    }
    /// Serial clocks for an XIP miss, including mode bits in ADDR_L.
    pub fn xip_cycles(&self, data_bits: u32) -> u64 {
        let spi = self.regs[(SPI_CTRLR0 / 4) as usize];
        let lanes = u32::from(self.lanes());
        let instruction = [0, 4, 8, 16][((spi >> 8) & 3) as usize];
        let address = ((spi >> 2) & 15) * 4;
        let prefix_lanes = if spi & 3 == 2 { lanes } else { 1 };
        let address_lanes = if spi & 3 == 0 { 1 } else { lanes };
        let clocks = instruction / prefix_lanes
            + address / address_lanes
            + ((spi >> 11) & 31)
            + data_bits / lanes;
        u64::from(clocks) * self.divisor()
    }

    pub fn xip_readiness(&self, flash: &SpiNor) -> XipReadiness {
        if !self.enabled() {
            return XipReadiness::Disabled;
        }
        if self.divisor() == 0 {
            return XipReadiness::ClockDisabled;
        }
        if self.regs[4] & 1 == 0 {
            return XipReadiness::SlaveNotSelected;
        }
        if self.pending.is_some() || self.ss_low || !self.tx.is_empty() {
            return XipReadiness::Busy;
        }
        if self.tmod() != 3 {
            return XipReadiness::WrongMode;
        }
        if self.frame_bits() != 32 || (self.regs[0] >> 21) & 3 == 3 {
            return XipReadiness::WrongFrameFormat;
        }
        let spi = self.regs[(SPI_CTRLR0 / 4) as usize];
        let inst = (spi >> 8) & 3;
        let addr = (spi >> 2) & 15;
        let command = (spi >> 24) as u8;
        let lanes = self.lanes();
        let wait = (spi >> 11) & 31;
        if inst == 0 {
            if !flash.continuous_read() || (command >> 4) & 3 != 2 {
                return XipReadiness::ContinuousModeRequired;
            }
            if addr * 4 < 24 || addr * 4 > 32 {
                return XipReadiness::WrongAddress;
            }
            if lanes != 4 && lanes != 2 {
                return XipReadiness::WrongFrameFormat;
            }
            if flash.continuous_lanes() != lanes {
                return XipReadiness::WrongFrameFormat;
            }
            if wait != if lanes == 4 { 4 } else { 2 } {
                return XipReadiness::WrongWaitCycles;
            }
            if addr * 4 + wait * u32::from(lanes) < 32 {
                return XipReadiness::WrongAddress;
            }
            if lanes == 4 && !flash.quad_enabled() {
                return XipReadiness::QuadNotEnabled;
            }
            if spi & 3 != 2 {
                return XipReadiness::WrongFrameFormat;
            }
        } else {
            if flash.continuous_read() {
                return XipReadiness::ContinuousModeRequired;
            }
            if inst != 2 || !matches!(command, 0x03 | 0x0b | 0x3b | 0x6b | 0xbb | 0xeb) {
                return XipReadiness::WrongCommand;
            }
            if addr
                != if command == 0xbb && wait == 2 {
                    7
                } else if command == 0xeb {
                    8
                } else {
                    6
                }
            {
                return XipReadiness::WrongAddress;
            }
            if (command == 0x03 && lanes != 1)
                || (matches!(command, 0xeb | 0x6b) && lanes != 4)
                || (matches!(command, 0xbb | 0x3b) && lanes != 2)
            {
                return XipReadiness::WrongFrameFormat;
            }
            if lanes == 4 && !flash.quad_enabled() {
                return XipReadiness::QuadNotEnabled;
            }
            let expected_type = if matches!(command, 0xbb | 0xeb) { 1 } else { 0 };
            if spi & 3 != expected_type {
                return XipReadiness::WrongFrameFormat;
            }
            let expected_wait = match command {
                0x03 => 0,
                0xbb => 2,
                0xeb => 4,
                _ => 8,
            };
            if wait != expected_wait {
                return XipReadiness::WrongWaitCycles;
            }
        }
        XipReadiness::Ready
    }
    /// Apply the flash state change caused by a successful XIP transaction.
    /// The caller reads payload bytes directly from its shared storage array.
    pub fn perform_xip_read(&self, flash: &mut SpiNor) -> Result<(), XipReadiness> {
        let readiness = self.xip_readiness(flash);
        if readiness != XipReadiness::Ready {
            return Err(readiness);
        }
        let spi = self.regs[(SPI_CTRLR0 / 4) as usize];
        let mode = if (spi >> 8) & 3 == 0 {
            Some((spi >> 24) as u8)
        } else {
            None
        };
        flash.xip_read(mode);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::components::spi_nor::LineLevel;
    use proptest::prelude::*;

    fn setup(divisor: u32) -> (DwApbSsi, SpiNor, Vec<u8>) {
        let mut s = DwApbSsi::default();
        let mut f = SpiNor::default();
        let mut data = vec![0xff; f.capacity];
        let l = LineLevels::default();
        s.write_reg(CTRLR0, 7 << 16, 0, &mut f, &mut data, l);
        s.write_reg(BAUDR, divisor, 0, &mut f, &mut data, l);
        s.write_reg(SER, 1, 0, &mut f, &mut data, l);
        s.write_reg(SSIENR, 1, 0, &mut f, &mut data, l);
        (s, f, data)
    }
    fn write(s: &mut DwApbSsi, f: &mut SpiNor, d: &mut [u8], byte: u32, now: u64) {
        s.write_reg(DR0, byte, now, f, d, LineLevels::default());
    }
    fn read(s: &mut DwApbSsi, f: &mut SpiNor, d: &mut [u8], reg: u32, now: u64) -> u32 {
        s.read_reg(reg, now, f, d, LineLevels::default())
    }
    /// RP2040 §4.10.10.4, Table 600. Wait for the complete address before asserting CS.
    #[test]
    fn long_address() {
        for n in 9..=15 {
            let (mut s, mut f, mut d) = setup(2);
            for (reg, v) in [
                (SSIENR, 0),
                (CTRLR0, 2 << 21 | 7 << 16 | 2 << 8),
                (SPI_CTRLR0, n << 2 | 1),
                (SSIENR, 1),
            ] {
                s.write_reg(reg, v, 0, &mut f, &mut d, LineLevels::default());
            }
            write(&mut s, &mut f, &mut d, 0, 0);
            assert!(!s.own_ss_low());
            write(&mut s, &mut f, &mut d, 0, 0);
            let end = u64::from(n + 2) * 2;
            assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, end - 1), 0);
            assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, end), 1);
        }
    }

    /// RP2040 §4.10.10.4, Fig. 157. One dummy write starts WAIT_CYCLES and NDF+1 frames.
    #[test]
    fn enhanced_read_without_header() {
        for width in [1, 2] {
            let (mut s, mut f, mut d) = setup(2);
            for (reg, v) in [
                (SSIENR, 0),
                (CTRLR0, width << 21 | 7 << 16 | 2 << 8),
                (CTRLR1, 1),
                (SPI_CTRLR0, 5 << 11),
                (SSIENR, 1),
            ] {
                s.write_reg(reg, v, 0, &mut f, &mut d, LineLevels::default());
            }
            write(&mut s, &mut f, &mut d, 0, 0);
            let frame = 16 >> width;
            assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, 9 + frame), 0);
            assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, 10 + frame), 1);
            assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, 10 + 2 * frame), 2);
            assert!(!s.own_ss_low());
        }
    }

    /// RP2040 §4.10.10.4.1. Header once, then data until TX FIFO empty.
    #[test]
    fn enhanced_transmit() {
        for width in [1, 2] {
            let (mut s, mut f, mut d) = setup(2);
            write(&mut s, &mut f, &mut d, 6, 0);
            s.advance(16, &mut f, &mut d, LineLevels::default());
            for (reg, v) in [
                (SSIENR, 0),
                (CTRLR0, width << 21 | 7 << 16 | 1 << 8),
                (SPI_CTRLR0, 2 << 8 | 6 << 2),
                (SSIENR, 1),
            ] {
                s.write_reg(reg, v, 16, &mut f, &mut d, LineLevels::default());
            }
            for b in [2, 16, 42, 43] {
                write(&mut s, &mut f, &mut d, b, 16);
            }
            s.advance(100, &mut f, &mut d, LineLevels::default());
            assert_eq!(&d[16..18], &[42, 43]);
            assert!(!s.own_ss_low());
        }
    }

    #[test]
    fn peek_reports_configured_and_identity_registers() {
        let (s, _, _) = setup(6);
        assert_eq!(s.peek_reg(CTRLR0), 7 << 16);
        assert_eq!(s.peek_reg(BAUDR), 6);
        assert_eq!(s.peek_reg(SSIENR), 1);
        assert_eq!(s.peek_reg(0x58), 0x5153_5049);
        assert_eq!(s.peek_reg(0x5c), 0x3430_312a);
    }
    #[test]
    fn peek_dr_preserves_rx_and_does_not_latch_underflow() {
        let (mut s, mut f, mut d) = setup(6);
        assert_eq!(s.peek_reg(DR0), 0);
        assert_eq!(s.peek_reg(RISR) & 4, 0);
        s.rx.push_back(0x1234);
        assert_eq!(s.peek_reg(DR0), 0x1234);
        assert_eq!(s.peek_reg(DR0 + 4), 0x1234);
        assert_eq!(s.peek_reg(RXFLR), 1);
        assert_eq!(read(&mut s, &mut f, &mut d, DR0, 0), 0x1234);
        assert_eq!(s.peek_reg(RXFLR), 0);
        assert_eq!(s.peek_reg(DR0), 0);
        assert_eq!(s.peek_reg(RISR) & 4, 0);
    }
    #[test]
    fn peek_interrupt_clear_registers_preserves_latched_bits() {
        let (mut s, mut f, mut d) = setup(6);
        for (offset, bit) in [(0x38, 2), (0x3c, 8), (0x40, 4), (0x44, 32)] {
            s.irq_latched = bit;
            assert_eq!(s.peek_reg(offset), bit);
            assert_eq!(s.peek_reg(RISR) & bit, bit);
            assert_eq!(read(&mut s, &mut f, &mut d, offset, 0), bit);
            assert_eq!(s.peek_reg(RISR) & bit, 0);
        }
        s.irq_latched = 2 | 4 | 8 | 32;
        assert_eq!(s.peek_reg(0x48), s.irq_latched);
        assert_eq!(read(&mut s, &mut f, &mut d, 0x48, 0), 2 | 4 | 8 | 32);
        assert_eq!(s.peek_reg(RISR) & (2 | 4 | 8 | 32), 0);
    }
    fn flash_command(f: &mut SpiNor, d: &mut [u8], bytes: &[u8]) {
        f.set_selected(true, d);
        for byte in bytes {
            f.shift(u32::from(*byte), 8, 1, LineLevels::default(), d);
        }
        f.set_selected(false, d);
    }
    #[test]
    fn sdk_xip_register_sequences() {
        // Values mirror the RP2040 pico-sdk boot_stage2 SPI_CTRLR0_XIP macros.
        for (name, lanes, addr_l, wait, command, continuous) in [
            ("generic_03h", 1u32, 6u32, 0u32, 0x03u32, false),
            ("w25q080", 4, 8, 4, 0x20, true),
            ("at25sf128a", 4, 8, 4, 0x20, true),
            ("is25lp080", 4, 8, 4, 0x20, true),
            ("w25x10cl", 2, 7, 2, 0x20, true),
        ] {
            let (mut s, mut f, mut d) = setup(2);
            s.write_reg(SSIENR, 0, 0, &mut f, &mut d, LineLevels::default());
            if lanes == 4 {
                flash_command(&mut f, &mut d, &[0x06]);
                flash_command(&mut f, &mut d, &[0x31, 0x02]);
            }
            if continuous {
                // The flash enters continuous mode during boot2's first I/O read.
                f.set_selected(true, &mut d);
                f.shift(
                    if lanes == 2 { 0xbb } else { 0xeb },
                    8,
                    1,
                    LineLevels::default(),
                    &mut d,
                );
                f.shift(0x0000_0020, 32, lanes as u8, LineLevels::default(), &mut d);
                f.set_selected(false, &mut d);
            }
            let ctrlr0 =
                (31 << 16) | (3 << 8) | ((lanes == 2) as u32) << 21 | ((lanes == 4) as u32) << 22;
            let spi = (command << 24)
                | (wait << 11)
                | (if continuous { 0 } else { 2 } << 8)
                | (addr_l << 2)
                | (if continuous { 2 } else { 0 });
            s.write_reg(CTRLR0, ctrlr0, 0, &mut f, &mut d, LineLevels::default());
            s.write_reg(SPI_CTRLR0, spi, 0, &mut f, &mut d, LineLevels::default());
            s.write_reg(SSIENR, 1, 0, &mut f, &mut d, LineLevels::default());
            // RP2040 §4.10.3, §4.10.10.6.1. Include both words of the cache line.
            assert_eq!(
                s.xip_cycles(64),
                match lanes {
                    1 => 192,
                    2 => 96,
                    4 => 56,
                    _ => unreachable!(),
                },
                "{name}"
            );
            assert_eq!(s.xip_readiness(&f), XipReadiness::Ready, "{name}");
        }
    }
    fn boot2_transaction(
        s: &mut DwApbSsi,
        f: &mut SpiNor,
        d: &mut [u8],
        bytes: &[u8],
        start: u64,
    ) -> Vec<u8> {
        for byte in bytes {
            write(s, f, d, u32::from(*byte), start);
        }
        let end = start + bytes.len() as u64 * 32;
        s.advance(end, f, d, LineLevels::default());
        (0..bytes.len())
            .map(|_| read(s, f, d, DR0, end) as u8)
            .collect()
    }
    #[test]
    fn resets_and_disable() {
        let (mut s, mut f, mut d) = setup(6);
        assert_eq!(read(&mut s, &mut f, &mut d, 0x58, 0), 0x5153_5049);
        assert_eq!(read(&mut s, &mut f, &mut d, 0x5c, 0), 0x3430_312a);
        assert_eq!(read(&mut s, &mut f, &mut d, SPI_CTRLR0, 0), 0x0300_0000);
        s.write_reg(CTRLR0, 31 << 16, 0, &mut f, &mut d, LineLevels::default());
        assert_eq!(read(&mut s, &mut f, &mut d, CTRLR0, 0), 7 << 16);
        write(&mut s, &mut f, &mut d, 0x9f, 0);
        s.write_reg(SSIENR, 0, 1, &mut f, &mut d, LineLevels::default());
        assert_eq!(read(&mut s, &mut f, &mut d, TXFLR, 1), 0);
        assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, 1), 0);
    }
    #[test]
    fn rom_jedec_and_boot2_status() {
        for divisor in [4, 6] {
            let (mut s, mut f, mut d) = setup(divisor);
            flash_command(&mut f, &mut d, &[0x06]);
            flash_command(&mut f, &mut d, &[0x31, 2]);
            s.set_cs_override(Some(true), 0, &mut f, &mut d, LineLevels::default());
            for (i, byte) in [0x9f, 0, 0, 0].into_iter().enumerate() {
                write(&mut s, &mut f, &mut d, byte, i as u64);
            }
            let end = 4 * 8 * u64::from(divisor);
            assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, end), 4);
            let got: Vec<_> = (0..4)
                .map(|_| read(&mut s, &mut f, &mut d, DR0, end) as u8)
                .collect();
            assert_eq!(&got[1..], &[0xef, 0x40, 0x15]);
            s.set_cs_override(None, end + 1, &mut f, &mut d, LineLevels::default());
            write(&mut s, &mut f, &mut d, 0x35, end + 2);
            write(&mut s, &mut f, &mut d, 0x35, end + 3);
            let finish = end + 2 + 16 * u64::from(divisor);
            assert_eq!(read(&mut s, &mut f, &mut d, SR, finish) & 5, 4);
            assert_eq!(read(&mut s, &mut f, &mut d, DR0, finish), 0);
            assert_eq!(read(&mut s, &mut f, &mut d, DR0, finish), 2);
            write(&mut s, &mut f, &mut d, 0x35, finish + 1);
            write(
                &mut s,
                &mut f,
                &mut d,
                0,
                finish + 1 + 9 * u64::from(divisor),
            );
            let end2 = finish + 1 + 17 * u64::from(divisor);
            assert_eq!(read(&mut s, &mut f, &mut d, DR0, end2), 0);
            assert_eq!(read(&mut s, &mut f, &mut d, DR0, end2), 0);
        }
    }
    #[test]
    fn rom_read_256_bytes_and_overflow() {
        let (mut s, mut f, mut d) = setup(6);
        for (i, b) in d.iter_mut().take(256).enumerate() {
            *b = i as u8;
        }
        s.set_cs_override(Some(true), 0, &mut f, &mut d, LineLevels::default());
        let mut now = 0;
        for (i, byte) in [0x03, 0, 0, 0].into_iter().enumerate() {
            write(&mut s, &mut f, &mut d, byte, now);
            now += 48;
            assert_eq!(read(&mut s, &mut f, &mut d, DR0, now), 0, "header {i}");
        }
        for expected in 0..=255u8 {
            write(&mut s, &mut f, &mut d, 0, now);
            now += 48;
            assert_eq!(read(&mut s, &mut f, &mut d, DR0, now) as u8, expected);
        }
        for _ in 0..17 {
            write(&mut s, &mut f, &mut d, 0, now);
            now += 48;
        }
        assert_eq!(read(&mut s, &mut f, &mut d, RXFLR, now), 16);
        assert_ne!(read(&mut s, &mut f, &mut d, RISR, now) & 8, 0);
    }
    #[test]
    fn rom_pad_exit_xip_through_ssi() {
        let (mut s, mut f, mut d) = setup(6);
        f.xip_read(Some(0xa0));
        let down = LineLevels([LineLevel::PullDown; 4]);
        let up = LineLevels([LineLevel::PullUp; 4]);
        s.set_cs_override(Some(false), 0, &mut f, &mut d, down);
        for _ in 0..4 {
            write(&mut s, &mut f, &mut d, 0, 0);
        }
        s.advance(192, &mut f, &mut d, down);
        assert!(f.continuous_read());
        s.set_cs_override(Some(true), 193, &mut f, &mut d, up);
        for _ in 0..4 {
            write(&mut s, &mut f, &mut d, 0, 193);
        }
        s.advance(385, &mut f, &mut d, up);
        s.set_cs_override(Some(false), 386, &mut f, &mut d, up);
        assert!(!f.continuous_read());
        s.set_cs_override(Some(true), 387, &mut f, &mut d, LineLevels::default());
        write(&mut s, &mut f, &mut d, 0xff, 387);
        write(&mut s, &mut f, &mut d, 0xff, 387);
        s.advance(483, &mut f, &mut d, LineLevels::default());
        s.set_cs_override(Some(false), 484, &mut f, &mut d, LineLevels::default());
        assert!(!f.continuous_read());
    }
    #[test]
    fn quad_entry_and_xip_readiness() {
        let (mut s, mut f, mut d) = setup(4);
        assert_eq!(
            boot2_transaction(&mut s, &mut f, &mut d, &[0x35, 0x35], 0)[1],
            2 // QE of the W25Q16JV-IQ
        );
        boot2_transaction(&mut s, &mut f, &mut d, &[0x06], 65);
        boot2_transaction(&mut s, &mut f, &mut d, &[0x01, 0, 2], 98);
        assert_eq!(
            boot2_transaction(&mut s, &mut f, &mut d, &[0x05, 0x05], 195)[1] & 1,
            0
        );
        assert!(f.quad_enabled());
        s.write_reg(SSIENR, 0, 300, &mut f, &mut d, LineLevels::default());
        s.write_reg(
            CTRLR0,
            (2 << 21) | (31 << 16) | (3 << 8),
            300,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(CTRLR1, 0, 300, &mut f, &mut d, LineLevels::default());
        s.write_reg(
            SPI_CTRLR0,
            (8 << 2) | (4 << 11) | (2 << 8) | 1,
            300,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(SSIENR, 1, 300, &mut f, &mut d, LineLevels::default());
        assert_ne!(s.xip_readiness(&f), XipReadiness::Ready);
        write(&mut s, &mut f, &mut d, 0xeb, 300);
        write(&mut s, &mut f, &mut d, 0xa0, 300);
        s.advance(500, &mut f, &mut d, LineLevels::default());
        assert!(f.continuous_read());
        s.write_reg(SSIENR, 0, 500, &mut f, &mut d, LineLevels::default());
        s.write_reg(
            SPI_CTRLR0,
            (0xa0 << 24) | (8 << 2) | (4 << 11) | 2,
            500,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(SSIENR, 1, 500, &mut f, &mut d, LineLevels::default());
        assert_eq!(s.xip_readiness(&f), XipReadiness::Ready);
        assert_eq!(s.perform_xip_read(&mut f), Ok(()));
        assert!(f.continuous_read());
        s.write_reg(SSIENR, 0, 501, &mut f, &mut d, LineLevels::default());
        f.xip_read(Some(0));
        s.write_reg(
            CTRLR0,
            (31 << 16) | (3 << 8),
            501,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(
            SPI_CTRLR0,
            (3 << 24) | (2 << 8) | (6 << 2),
            501,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(SSIENR, 1, 501, &mut f, &mut d, LineLevels::default());
        assert_eq!(s.xip_readiness(&f), XipReadiness::Ready);
        s.chip_reset(&mut f, &mut d);
        assert!(f.quad_enabled());
    }
    #[test]
    fn dual_continuous_xip_matches_flash_lane_width() {
        let (mut s, mut f, mut d) = setup(4);
        f.set_selected(true, &mut d);
        f.shift(0xbb, 8, 1, LineLevels::default(), &mut d);
        f.shift(0x20, 32, 2, LineLevels::default(), &mut d);
        f.shift(0, 4, 2, LineLevels::default(), &mut d);
        f.set_selected(false, &mut d);
        assert_eq!(f.continuous_lanes(), 2);
        s.write_reg(SSIENR, 0, 0, &mut f, &mut d, LineLevels::default());
        s.write_reg(
            CTRLR0,
            (1 << 21) | (31 << 16) | (3 << 8),
            0,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(
            SPI_CTRLR0,
            (0x20 << 24) | (8 << 2) | (2 << 11) | 2,
            0,
            &mut f,
            &mut d,
            LineLevels::default(),
        );
        s.write_reg(SSIENR, 1, 0, &mut f, &mut d, LineLevels::default());
        assert_eq!(s.xip_readiness(&f), XipReadiness::Ready);
        s.perform_xip_read(&mut f).unwrap();
        assert_eq!(f.continuous_lanes(), 2);
    }
    proptest! {
        #[test]
        fn random_serial_reads(address in 0usize..1024, length in 1usize..64, div in 1u64..128, gap in 0u64..1000) {
            let baud = (div * 2) as u32;
            let (mut s, mut f, mut d) = setup(baud);
            for (i, b) in d.iter_mut().enumerate().take(2048) { *b = (i as u8).wrapping_mul(37); }
            s.set_cs_override(Some(true), 0, &mut f, &mut d, LineLevels::default());
            let mut now = 0;
            for byte in [0x03, (address >> 16) as u32, (address >> 8) as u32, address as u32] {
                write(&mut s, &mut f, &mut d, byte, now); now += u64::from(baud) * 8 + gap;
                let _ = read(&mut s, &mut f, &mut d, DR0, now);
            }
            for i in 0..length {
                write(&mut s, &mut f, &mut d, 0, now); now += u64::from(baud) * 8 + gap;
                prop_assert_eq!(read(&mut s, &mut f, &mut d, DR0, now) as u8, d[address + i]);
            }
        }
    }
}
