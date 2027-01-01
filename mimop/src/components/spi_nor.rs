//! W25Q serial NOR model. Timed controllers expose BUSY after array updates.
//! SFDP returns FFh. Floating input lanes resolve low. CPOL/CPHA are ignored.
//! The controller's chip reset does not reset this flash; 66h/99h preserves
//! nonvolatile status bits while clearing volatile protocol state.
//! Storage belongs to the caller and should be initialized to FFh for erased flash.

mod restore;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// Electrical state of one pad while the controller supplies transfer bits.
pub enum LineLevel {
    #[default]
    Driven,
    PullUp,
    PullDown,
    Floating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Pad states in SD0, SD1, SD2, SD3 order.
pub struct LineLevels(pub [LineLevel; 4]);
impl Default for LineLevels {
    fn default() -> Self {
        Self([LineLevel::Driven; 4])
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Phase {
    Command,
    Address(u8, u32),
    Dummy(u8),
    Input,
    Read,
    Ignore,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpiNor {
    pub jedec_id: [u8; 3],
    pub unique_id: [u8; 8],
    pub capacity: usize,
    // Diagnostics do not affect the flash protocol.
    #[serde(skip)]
    pub unsupported_count: u64,
    #[serde(skip)]
    pub last_unsupported: Option<u8>,
    #[serde(skip)]
    pub unsupported_config_count: u64,
    sr: [u8; 3],
    wel: bool,
    power_down: bool,
    reset_armed: bool,
    continuous: bool,
    continuous_lanes: u8,
    selected: bool,
    command: u8,
    phase: Phase,
    input: u8,
    input_bits: u8,
    output: u8,
    output_bits: u8,
    address: u32,
    read_index: usize,
    write_count: usize,
    page_data: bool,
    modification_generation: u64,
    now: u64,
    ticks_per_us: u64,
    busy_until: u64,
    /// Opt-in preimages for controllers with a non-coherent XIP cache.
    pub changed_lines: Option<std::collections::BTreeMap<u32, [u8; 8]>>,
}
impl Default for SpiNor {
    fn default() -> Self {
        Self {
            jedec_id: [0xef, 0x40, 0x15],
            unique_id: *b"MIMOP\0\0\x01",
            capacity: 2 * 1024 * 1024,
            unsupported_count: 0,
            last_unsupported: None,
            unsupported_config_count: 0,
            sr: [0; 3],
            wel: false,
            power_down: false,
            reset_armed: false,
            continuous: false,
            continuous_lanes: 0,
            selected: false,
            command: 0,
            phase: Phase::Command,
            input: 0,
            input_bits: 0,
            output: 0,
            output_bits: 0,
            address: 0,
            read_index: 0,
            write_count: 0,
            page_data: false,
            modification_generation: 0,
            now: 0,
            ticks_per_us: 0,
            busy_until: 0,
            changed_lines: None,
        }
    }
}
impl SpiNor {
    const W25Q256JV_ID: [u8; 3] = [0xef, 0x40, 0x19];

    #[inline]
    pub fn w25q256jv() -> Self {
        Self {
            jedec_id: Self::W25Q256JV_ID,
            capacity: 1 << 25,
            sr: [0, 2, 0],
            ..Self::default()
        }
    }

    // Keep the wire opcode in snapshots so address phase widths remain checkable.
    fn decoded_command(&self) -> (u8, u8) {
        match self.command {
            0x32 | 0x38 | 0xa2
                if matches!(self.jedec_id, [0xc2, 0x28, 0x17] | [0x85, 0x60, 0x15]) =>
            {
                (0x02, 24)
            }
            0xbb | 0xeb => (self.command, 32), // Includes eight mode bits.
            0x03 | 0x0b | 0x3b | 0x6b | 0x02 | 0x20 | 0x52 | 0xd8 | 0x90 | 0x5a => {
                (self.command, 24)
            }
            _ if self.capacity <= 1 << 24 => (self.command, 0),
            0x13 => (0x03, 32),
            0x0c => (0x0b, 32),
            0x6c => (0x6b, 32),
            0x12 => (0x02, 32),
            0x21 => (0x20, 32),
            0xdc => (0xd8, 32),
            _ => (self.command, 0),
        }
    }

    /// Timed controllers supply their clock before each transaction.
    pub fn set_time(&mut self, now: u64, ticks_per_us: u64) {
        self.now = now;
        self.ticks_per_us = ticks_per_us;
    }
    fn remember_erased(&mut self, base: usize, data: &[u8]) {
        if let Some(lines) = &mut self.changed_lines {
            for (i, line) in data.as_chunks::<8>().0.iter().copied().enumerate() {
                if line != [0xff; 8] {
                    lines.entry((base + i * 8) as u32).or_insert(line);
                }
            }
        }
    }
    /// Changes only when a program or erase alters an array byte.
    #[inline]
    pub fn modification_generation(&self) -> u64 {
        self.modification_generation
    }
    #[inline]
    pub fn write_enabled(&self) -> bool {
        self.wel
    }
    #[inline]
    pub fn continuous_read(&self) -> bool {
        self.continuous
    }
    #[inline]
    pub fn continuous_lanes(&self) -> u8 {
        self.continuous_lanes
    }
    #[inline]
    pub fn quad_enabled(&self) -> bool {
        if self.jedec_id == [0xc2, 0x28, 0x17] {
            self.sr[0] & 0x40 != 0
        } else {
            self.sr[1] & 2 != 0
        }
    }
    #[inline]
    pub fn powered_down(&self) -> bool {
        self.power_down
    }
    #[inline]
    pub fn status(&self, number: usize) -> u8 {
        match number {
            1 => {
                (self.sr[0] & !3) | (u8::from(self.wel) << 1) | u8::from(self.now < self.busy_until)
            }
            2 | 3 => self.sr[number - 1],
            _ => 0,
        }
    }
    #[inline]
    pub fn set_selected(&mut self, selected: bool, storage: &mut [u8]) {
        if self.selected == selected {
            return;
        }
        let (command, _) = self.decoded_command();
        if !selected
            && self.wel
            && (!matches!(command, 0x20 | 0x52 | 0xd8) || matches!(self.phase, Phase::Ignore))
            && matches!(
                command,
                0x02 | 0x20 | 0x52 | 0xd8 | 0xc7 | 0x60 | 0x01 | 0x31 | 0x11
            )
        {
            match command {
                0x20 | 0x52 | 0xd8 => {
                    let size = match command {
                        0x20 => 4096,
                        0x52 => 32768,
                        _ => 65536,
                    };
                    let base = ((self.address as usize % self.capacity) / size) * size;
                    let end = base.saturating_add(size).min(storage.len());
                    if base < end && storage[base..end].iter().any(|&byte| byte != 0xff) {
                        self.remember_erased(base, &storage[base..end]);
                        storage[base..end].fill(0xff);
                        self.modification_generation = self.modification_generation.wrapping_add(1);
                    }
                }
                0xc7 | 0x60 if storage.iter().any(|&byte| byte != 0xff) => {
                    self.remember_erased(0, storage);
                    storage.fill(0xff);
                    self.modification_generation = self.modification_generation.wrapping_add(1);
                }
                _ => {}
            }
            // W25Q16JV and W25Q32JV AC characteristics, typical durations.
            let us = match command {
                2 if self.page_data => 400,
                0x20 => 45000,
                0x52 => 120000,
                0xd8 => 150000,
                0xc7 | 0x60 if self.capacity == 1 << 21 => 5000000,
                0xc7 | 0x60 if self.capacity == 1 << 22 => 10000000,
                _ => 0,
            };
            self.busy_until = self
                .now
                .saturating_add(self.ticks_per_us.saturating_mul(us));
            self.wel = false;
        }
        if selected {
            self.phase = if self.continuous {
                Phase::Address(32, 0)
            } else {
                Phase::Command
            };
            self.input = 0;
            self.input_bits = 0;
            self.output_bits = 0;
            self.read_index = 0;
            self.write_count = 0;
            self.page_data = false;
            self.command = if self.continuous {
                if self.continuous_lanes == 2 {
                    0xbb
                } else {
                    0xeb
                }
            } else {
                0
            };
        }
        self.selected = selected;
    }
    /// Shift most-significant-bit-first transfer bits through the selected flash.
    /// In continuous mode the flash samples its saved lane width even if the
    /// controller switches to one-lane frames during XIP exit.
    #[inline]
    pub fn shift(
        &mut self,
        bits: u32,
        count: u8,
        lanes: u8,
        lines: LineLevels,
        storage: &mut [u8],
    ) -> u32 {
        if !self.selected || !matches!(lanes, 1 | 2 | 4) {
            return 0;
        }
        if !count.is_multiple_of(lanes) {
            self.unsupported_config_count += 1;
            return 0;
        }
        if lanes == 1 {
            let mut result = 0;
            for clock in 0..count {
                result = (result << 1) | u32::from(self.output_bit(storage));
                let width = if self.continuous && matches!(self.phase, Phase::Address(..)) {
                    self.continuous_lanes
                } else {
                    1
                };
                for lane in 0..width {
                    let driven = if lane == 0 {
                        (bits >> (count - clock - 1)) & 1
                    } else {
                        0
                    };
                    let sampled = match lines.0[lane as usize] {
                        LineLevel::Driven => driven,
                        LineLevel::PullUp => 1,
                        _ => 0,
                    };
                    self.input_bit(sampled as u8, storage);
                }
            }
            return result;
        }
        let mut result = 0;
        for i in (0..count).step_by(lanes as usize) {
            let mut incoming = 0;
            for lane in 0..lanes {
                let position = count - i - 1 - lane;
                let bit = if position < 32 {
                    (bits >> position) & 1
                } else {
                    0
                };
                let sampled = match lines.0[lane as usize] {
                    LineLevel::Driven => bit,
                    LineLevel::PullUp => 1,
                    _ => 0,
                };
                incoming = (incoming << 1) | sampled;
            }
            for lane in (0..lanes).rev() {
                result = (result << 1) | u32::from(self.output_bit(storage));
                self.input_bit(((incoming >> lane) & 1) as u8, storage);
            }
        }
        result
    }
    fn output_bit(&mut self, storage: &[u8]) -> u8 {
        if !matches!(self.phase, Phase::Read) {
            return 0;
        }
        if self.output_bits == 0 {
            self.output = self.read_byte(storage);
            self.output_bits = 8;
        }
        self.output_bits -= 1;
        (self.output >> self.output_bits) & 1
    }
    fn read_period(&self) -> usize {
        let (command, _) = self.decoded_command();
        match command {
            0x03 | 0x0b | 0x3b | 0x6b | 0xbb | 0xeb => {
                if command == self.command {
                    self.capacity.min(1 << 24)
                } else {
                    self.capacity
                }
            }
            0x9f => 3,
            0x90 => 2,
            0x4b => 8,
            _ => 1,
        }
    }
    fn read_byte(&mut self, storage: &[u8]) -> u8 {
        let index = self.read_index;
        let period = self.read_period();
        self.read_index = (index + 1) % period;
        let (command, _) = self.decoded_command();
        if matches!(command, 0x6b | 0xeb) && !self.quad_enabled() {
            return 0xff;
        }
        match command {
            0x03 | 0x0b | 0x3b | 0x6b | 0xbb | 0xeb => storage
                .get((self.address as usize + index) % period)
                .copied()
                .unwrap_or(0xff),
            0x05 => self.status(1),
            0x35 => self.status(2),
            0x15 => self.status(3),
            0x9f => self.jedec_id[index % 3],
            0x90 => [self.jedec_id[0], 0x14][index % 2],
            0x4b => self.unique_id[index % 8],
            0xab => 0x14,
            _ => 0xff,
        }
    }
    fn input_bit(&mut self, bit: u8, storage: &mut [u8]) {
        match &mut self.phase {
            Phase::Address(bits, value) => {
                *value = (*value << 1) | u32::from(bit);
                *bits -= 1;
                if *bits == 0 {
                    let value = *value;
                    let (command, _) = self.decoded_command();
                    if matches!(command, 0xbb | 0xeb) {
                        self.address = value >> 8;
                        self.continuous = (((value as u8) >> 4) & 3) == 0b10;
                        self.continuous_lanes = if self.continuous {
                            if command == 0xbb { 2 } else { 4 }
                        } else {
                            0
                        };
                    } else {
                        self.address = value;
                    }
                    self.address = (self.address as usize % self.capacity) as u32;
                    self.phase = match command {
                        0x03 | 0xbb => Phase::Read,
                        0x0b | 0x3b | 0x6b | 0xeb => Phase::Dummy(match command {
                            0xeb => 16,
                            0x6b => 32,
                            0x3b => 16,
                            _ => 8,
                        }),
                        0x5a => Phase::Dummy(8),
                        0x02 => Phase::Input,
                        0x20 | 0x52 | 0xd8 => Phase::Ignore,
                        _ => Phase::Read,
                    };
                }
            }
            Phase::Dummy(bits) => {
                *bits -= 1;
                if *bits == 0 {
                    self.phase = Phase::Read;
                }
            }
            Phase::Ignore | Phase::Read => {}
            Phase::Command | Phase::Input => {
                self.input = (self.input << 1) | bit;
                self.input_bits += 1;
                if self.input_bits == 8 {
                    let byte = self.input;
                    self.input = 0;
                    self.input_bits = 0;
                    if matches!(self.phase, Phase::Command) {
                        self.begin_command(byte);
                    } else {
                        self.write_byte(byte, storage);
                    }
                }
            }
        }
    }
    fn begin_command(&mut self, command: u8) {
        self.command = command;
        if self.now < self.busy_until && !matches!(command, 5 | 0x35 | 0x15) {
            self.phase = Phase::Ignore;
            return;
        }
        if self.power_down && !matches!(command, 0xab | 0x66 | 0x99) {
            self.phase = Phase::Ignore;
            return;
        }
        let (_, width) = self.decoded_command();
        self.phase = match command {
            _ if width != 0 => Phase::Address(width, 0),
            0x4b => Phase::Dummy(32),
            0x9f | 0x05 | 0x35 | 0x15 => Phase::Read,
            0xab => {
                self.power_down = false;
                Phase::Dummy(24)
            }
            0x01 | 0x31 | 0x11 => Phase::Input,
            0x06 => {
                self.wel = true;
                Phase::Ignore
            }
            0x04 => {
                self.wel = false;
                Phase::Ignore
            }
            0xb9 => {
                self.power_down = true;
                Phase::Ignore
            }
            0x66 => {
                self.reset_armed = true;
                Phase::Ignore
            }
            0x99 => {
                if self.reset_armed {
                    self.continuous = false;
                    self.continuous_lanes = 0;
                    self.wel = false;
                    self.power_down = false;
                }
                self.reset_armed = false;
                Phase::Ignore
            }
            0xff | 0xc7 | 0x60 => {
                if command == 0xff {
                    self.continuous = false;
                    self.continuous_lanes = 0;
                }
                Phase::Ignore
            }
            _ => {
                self.unsupported_count += 1;
                self.last_unsupported = Some(command);
                Phase::Ignore
            }
        };
    }
    fn write_byte(&mut self, byte: u8, storage: &mut [u8]) {
        let (command, _) = self.decoded_command();
        if self.wel {
            match command {
                0x01 => {
                    if self.write_count < 2 {
                        self.sr[self.write_count] = if self.write_count == 0 {
                            byte & !3
                        } else {
                            byte
                        };
                    }
                }
                0x31 => self.sr[1] = byte,
                0x11 => self.sr[2] = byte,
                0x02 => {
                    self.page_data = true;
                    let page = (self.address as usize % self.capacity) & !255;
                    let offset = (self.address as usize + self.write_count) & 255;
                    if let Some(&cell) = storage.get(page + offset) {
                        let programmed = cell & byte;
                        if programmed != cell {
                            let base = (page + offset) & !7;
                            if let Some(lines) = &mut self.changed_lines
                                && let Some(line) = storage.get(base..base + 8)
                            {
                                lines
                                    .entry(base as u32)
                                    .or_insert_with(|| line.try_into().unwrap());
                            }
                            storage[page + offset] = programmed;
                            self.modification_generation =
                                self.modification_generation.wrapping_add(1);
                        }
                    }
                }
                _ => {}
            }
        }
        // W25Q256JV-IQ has QE fixed high.
        if self.capacity > 1 << 24 && self.jedec_id == Self::W25Q256JV_ID {
            self.sr[1] |= 2;
        }
        // Page programs wrap within the page. Status writes ignore bytes after SR2.
        self.write_count = if command == 0x02 {
            (self.write_count + 1) & 255
        } else {
            (self.write_count + 1).min(2)
        };
    }
    #[inline]
    pub fn xip_read(&mut self, mode: Option<u8>) {
        if let Some(mode) = mode {
            self.continuous = (mode >> 4) & 3 == 0b10;
            self.continuous_lanes = if self.continuous {
                if self.continuous_lanes == 0 {
                    4
                } else {
                    self.continuous_lanes
                }
            } else {
                0
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_io_read_starts_immediately_after_eight_mode_bits() {
        let mut flash = SpiNor::default();
        let mut data = vec![0xff; flash.capacity];
        data[0x123] = 0xa5;
        flash.set_selected(true, &mut data);
        flash.shift(0xbb, 8, 1, LineLevels::default(), &mut data);
        flash.shift(0x0001_2320, 32, 2, LineLevels::default(), &mut data);
        assert_eq!(flash.shift(0, 8, 2, LineLevels::default(), &mut data), 0xa5);
        flash.set_selected(false, &mut data);
        assert!(flash.continuous_read());
    }
    fn transaction(f: &mut SpiNor, data: &mut [u8], bytes: &[u8]) -> Vec<u8> {
        f.set_selected(true, data);
        let out = bytes
            .iter()
            .map(|b| f.shift(u32::from(*b), 8, 1, LineLevels::default(), data) as u8)
            .collect();
        f.set_selected(false, data);
        out
    }
    /// W25Q16JV §9 AC characteristics, tPP, tSE, tBE1, tBE2 and tCE.
    #[test]
    fn busy_tracks_virtual_time_across_restore() {
        for (cmd, us) in [
            (2, 400),
            (0x20, 45000),
            (0x52, 120000),
            (0xd8, 150000),
            (0x60, 5000000),
        ] {
            let mut f = SpiNor::default();
            let mut data = [0xff; 256];
            f.set_time(10, 125);
            transaction(&mut f, &mut data, &[6]);
            transaction(&mut f, &mut data, &[cmd, 0, 0, 0, 0]);
            f.set_time(10 + us * 125 / 2, 125);
            let mut f: SpiNor = postcard::from_bytes(&postcard::to_allocvec(&f).unwrap()).unwrap();
            transaction(&mut f, &mut data, &[6]);
            assert_eq!(transaction(&mut f, &mut data, &[5, 0])[1] & 3, 1);
            f.set_time(10 + us * 125, 125);
            assert_eq!(transaction(&mut f, &mut data, &[5, 0])[1] & 3, 0);
        }
    }
    #[test]
    fn nordic_page_program() {
        for opcode in [0x32, 0x38] {
            let mut f = SpiNor {
                jedec_id: [0xc2, 0x28, 0x17],
                ..Default::default()
            };
            let mut data = [255; 8];
            transaction(&mut f, &mut data, &[6]);
            transaction(&mut f, &mut data, &[opcode, 0, 0, 1, 42]);
            assert_eq!(data[1], 42);
        }
    }
    #[test]
    fn four_byte_commands() {
        let mut f = SpiNor::default();
        for cmd in [0x13, 0x0c, 0x6c, 0x12, 0x21, 0xdc] {
            transaction(&mut f, &mut [], &[cmd]);
            assert_eq!(f.last_unsupported, Some(cmd));
        }

        let mut f = SpiNor::w25q256jv();
        assert_eq!(f.capacity, 1 << 25);
        assert_eq!(f.jedec_id, [0xef, 0x40, 0x19]);
        transaction(&mut f, &mut [], &[6]);
        transaction(&mut f, &mut [], &[0x31, 0]);
        assert!(f.quad_enabled());
        let mut data = vec![0xff; f.capacity];
        data[0] = 0x55;
        let out = transaction(&mut f, &mut data, &[3, 0xff, 0xff, 0xff, 0, 0]);
        assert_eq!(out[5], 0x55);
        let page = 0x101_2300;
        transaction(&mut f, &mut data, &[6]);
        transaction(&mut f, &mut data, &[0x12, 1, 1, 0x23, 0xff, 0x42, 0x81]);
        assert_eq!(data[page], 0x81);
        assert!(!f.write_enabled());
        for (cmd, dummy, lanes) in [(0x13, 0, 1), (0x0c, 8, 1), (0x6c, 32, 4)] {
            f.set_selected(true, &mut data);
            f.shift(cmd, 8, 1, Default::default(), &mut data);
            f.shift(0x101_23ff, 32, 1, Default::default(), &mut data);
            f.shift(0, dummy, lanes, Default::default(), &mut data);
            assert_eq!(f.shift(0, 8, lanes, Default::default(), &mut data), 0x42);
            f.set_selected(false, &mut data);
        }
        for (cmd, size) in [(0x21, 4096), (0xdc, 65536)] {
            let base = page / size * size;
            data[base - 1..=base + size].fill(0);
            transaction(&mut f, &mut data, &[6]);
            transaction(&mut f, &mut data, &[cmd, 1, 1, 0x23]);
            assert!(f.write_enabled());
            assert_eq!(data[page], 0);
            transaction(&mut f, &mut data, &[cmd, 1, 1, 0x23, 0xff]);
            assert!(data[base..base + size].iter().all(|&b| b == 0xff));
            assert_eq!((data[base - 1], data[base + size]), (0, 0));
        }
    }
    #[test]
    fn status_program_erase_and_reset() {
        let mut f = SpiNor::default();
        let mut data = vec![0xff; f.capacity];
        transaction(&mut f, &mut data, &[0x02, 0, 0, 0xff, 0x00]);
        assert_eq!(data[255], 0xff);
        transaction(&mut f, &mut data, &[0x06]);
        assert!(f.write_enabled());
        transaction(&mut f, &mut data, &[0x02, 0, 0, 0xff, 0x0f, 0xf0]);
        assert_eq!(data[255], 0x0f);
        assert_eq!(data[0], 0xf0);
        assert!(!f.write_enabled());
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x02, 0, 0, 0xff, 0xf0]);
        assert_eq!(data[255], 0);
        transaction(&mut f, &mut data, &[0x20, 0, 0, 0]);
        assert_eq!(data[255], 0);
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x20, 0, 0, 0]);
        assert_eq!(data[255], 0xff);
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x01, 0, 2]);
        assert_eq!(f.status(2) & 2, 2);
        transaction(&mut f, &mut data, &[0x66]);
        transaction(&mut f, &mut data, &[0x99]);
        assert_eq!(f.status(2) & 2, 2);
        assert!(!f.write_enabled());
    }
    #[test]
    fn incomplete_address_does_not_erase_or_clear_wel() {
        for command in [0x20, 0x52, 0xd8] {
            for address_bytes in 0..3 {
                let mut f = SpiNor::default();
                let mut data = vec![0; f.capacity];
                transaction(&mut f, &mut data, &[0x03, 0x01, 0x20, 0x00]);
                assert_eq!(f.address, 0x012000);
                transaction(&mut f, &mut data, &[0x06]);
                let generation = f.modification_generation();

                let mut erase = vec![command];
                erase.extend_from_slice(&[0x02, 0x34][..address_bytes]);
                transaction(&mut f, &mut data, &erase);

                assert!(
                    data.iter().all(|&byte| byte == 0),
                    "{command:#04x} with {address_bytes} address bytes"
                );
                assert_eq!(f.modification_generation(), generation);
                assert!(f.write_enabled());
            }
        }
    }
    #[test]
    fn continuous_exit_and_ids() {
        let mut f = SpiNor::default();
        let mut data = vec![0xff; f.capacity];
        data[0] = 0x42;
        let id = transaction(&mut f, &mut data, &[0x9f, 0, 0, 0]);
        assert_eq!(&id[1..], &[0xef, 0x40, 0x15]);
        let uid = transaction(&mut f, &mut data, &[0x4b, 0, 0, 0, 0, 0, 0]);
        assert_eq!(uid[5], f.unique_id[0]);
        f.set_selected(true, &mut data);
        f.shift(0xeb, 8, 1, LineLevels::default(), &mut data);
        f.shift(0xa0, 32, 4, LineLevels::default(), &mut data);
        f.shift(0, 16, 4, LineLevels::default(), &mut data);
        f.set_selected(false, &mut data);
        assert!(f.continuous_read());
        let pull_down = LineLevels([LineLevel::PullDown; 4]);
        let pull_up = LineLevels([LineLevel::PullUp; 4]);
        f.shift(0, 32, 1, pull_down, &mut data);
        f.set_selected(true, &mut data);
        f.shift(0, 8, 1, pull_up, &mut data);
        f.set_selected(false, &mut data);
        assert!(!f.continuous_read());
        transaction(&mut f, &mut data, &[0xff, 0xff]);
        let read = transaction(&mut f, &mut data, &[0x03, 0, 0, 0, 0]);
        assert_eq!(read[4], 0x42);
        transaction(&mut f, &mut data, &[0xfe]);
        assert_eq!(f.last_unsupported, Some(0xfe));
    }
    #[test]
    fn block_chip_erase_power_down_and_sfdp() {
        let mut f = SpiNor::default();
        let mut data = vec![0; f.capacity];
        for (command, address, size) in [(0x52, 0x12345usize, 32768usize), (0xd8, 0x23456, 65536)] {
            transaction(&mut f, &mut data, &[0x06]);
            transaction(
                &mut f,
                &mut data,
                &[
                    command,
                    (address >> 16) as u8,
                    (address >> 8) as u8,
                    address as u8,
                ],
            );
            let base = address / size * size;
            assert!(data[base..base + size].iter().all(|b| *b == 0xff));
            assert_eq!(data[base - 1], 0);
        }
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x60]);
        assert!(data.iter().all(|b| *b == 0xff));
        let sfdp = transaction(&mut f, &mut data, &[0x5a, 0, 0, 0, 0, 0]);
        assert_eq!(sfdp[5], 0xff);
        transaction(&mut f, &mut data, &[0xb9]);
        let asleep = transaction(&mut f, &mut data, &[0x9f, 0]);
        assert_eq!(asleep[1], 0);
        let release = transaction(&mut f, &mut data, &[0xab, 0, 0, 0, 0]);
        assert_eq!(release[4], 0x14);
    }

    #[test]
    fn quad_array_read_requires_qe() {
        let mut f = SpiNor::default();
        let mut data = vec![0xff; f.capacity];
        data[0] = 0x42;
        let read_quad = |f: &mut SpiNor, data: &mut [u8]| {
            f.set_selected(true, data);
            f.shift(0x6b, 8, 1, LineLevels::default(), data);
            f.shift(0, 24, 1, LineLevels::default(), data);
            f.shift(0, 32, 1, LineLevels::default(), data);
            let value = f.shift(0, 8, 4, LineLevels::default(), data);
            f.set_selected(false, data);
            value
        };
        assert_ne!(read_quad(&mut f, &mut data), 0x42);
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x31, 2]);
        assert_eq!(read_quad(&mut f, &mut data), 0x42);
    }
}
