//! Serial NOR flash of the W25Q command set, with the differences of the GD25Q and P25Q
//! devices. Timed controllers expose BUSY after array updates. Floating input lanes resolve low. CPOL/CPHA are ignored.
//! The controller's chip reset does not reset this flash; 66h/99h returns the status
//! registers to their nonvolatile values and clears the protocol state.
//! The WP pin has no effect, which is its state with QE set.
//! A read of an area whose program or erase is suspended returns the finished data.
//! Storage belongs to the caller and should be initialized to FFh for erased flash.

mod chip;
mod restore;
pub use chip::FlashChip;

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
    /// The nonvolatile copy of `sr`.
    stored: [u8; 3],
    status_input: [u8; 2],
    volatile_enable: bool,
    wel: bool,
    high_performance: bool,
    /// The last operation that made the device busy.
    operation: u8,
    /// The opcode of a suspended operation and the ticks it still needs.
    suspended: Option<(u64, u8)>,
    /// Sectors and blocks without their individual lock.
    unlocked: std::collections::BTreeSet<u32>,
    /// Security registers, each in its 512 bytes. Empty until the first program.
    security: Vec<u8>,
    /// Burst length of quad reads, or 0.
    wrap: u8,
    power_down: bool,
    reset_armed: bool,
    continuous: bool,
    continuous_lanes: u8,
    /// Continuous reads repeat E7h in place of EBh.
    continuous_word: bool,
    selected: bool,
    /// The command was allowed when its opcode arrived.
    accepted: bool,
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
            // QE is fixed at one in the IQ order code. 11 is the default drive strength.
            sr: [0, 2, 0x60],
            stored: [0, 2, 0x60],
            status_input: [0; 2],
            volatile_enable: false,
            wel: false,
            high_performance: false,
            operation: 0,
            suspended: None,
            unlocked: Default::default(),
            security: Vec::new(),
            wrap: 0,
            power_down: false,
            reset_armed: false,
            continuous: false,
            continuous_lanes: 0,
            continuous_word: false,
            selected: false,
            accepted: true,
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
            ..Self::default()
        }
    }

    // Keep the wire opcode in snapshots so address phase widths remain checkable.
    fn decoded_command(&self) -> (u8, u8) {
        if !self.knows(self.command) {
            return (self.command, 0);
        }
        match self.command {
            0x32 => (0x02, 24),
            0x38 | 0xa2 if matches!(self.maker(), chip::Maker::Macronix | chip::Maker::Puya) => {
                (0x02, 24)
            }
            // Includes eight mode or wrap bits.
            0xbb | 0xeb | 0xe7 | 0x92 | 0x94 | 0x77 => (self.command, 32),
            0x03 | 0x0b | 0x3b | 0x6b | 0x02 | 0x20 | 0x52 | 0xd8 | 0x90 | 0x5a | 0x81 | 0x42
            | 0x44 | 0x48 | 0x36 | 0x39 | 0x3d | 0xa3 => (self.command, 24),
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
        if self.maker() == chip::Maker::Macronix {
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
            2 => {
                let suspended = self
                    .suspended
                    .map_or(0, |(_, operation)| self.suspend_bits(operation));
                self.sr[1] | suspended | (u8::from(self.high_performance) << 5)
            }
            3 => self.sr[2],
            _ => 0,
        }
    }
    #[inline]
    pub fn set_selected(&mut self, selected: bool, storage: &mut [u8]) {
        if self.selected == selected {
            return;
        }
        if !selected {
            self.finish_command(storage);
        } else {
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
            self.command = match (self.continuous, self.continuous_lanes) {
                (false, _) => 0,
                (true, 2) => 0xbb,
                (true, _) if self.continuous_word => 0xe7,
                (true, _) => 0xeb,
            };
        }
        self.selected = selected;
    }

    /// What a command does when CS goes high after its last byte.
    fn finish_command(&mut self, storage: &mut [u8]) {
        let (command, _) = self.decoded_command();
        let complete = match command {
            0x20 | 0x52 | 0xd8 | 0x81 | 0x44 | 0x36 | 0x39 => matches!(self.phase, Phase::Ignore),
            0x01 | 0x31 | 0x11 => self.write_count > 0,
            _ => true,
        } && !matches!(self.phase, Phase::Address(..));
        if !complete || !self.accepted {
            return;
        }
        if matches!(command, 0x01 | 0x31 | 0x11) {
            let volatile = self.volatile_enable && !self.wel;
            if self.wel || volatile {
                let bytes = self.status_input;
                self.write_status(command, &bytes[..self.write_count], volatile);
                if !volatile {
                    self.start(command);
                }
                self.volatile_enable = false;
            }
            return;
        }
        if !self.wel {
            return;
        }
        match command {
            0x36 => {
                let region = self.lock_region(self.address as usize);
                self.unlocked.remove(&(region.start as u32));
            }
            0x39 => {
                let region = self.lock_region(self.address as usize);
                self.unlocked.insert(region.start as u32);
            }
            0x7e => self.unlocked.clear(),
            0x98 => {
                let mut address = 0;
                while address < self.capacity {
                    self.unlocked.insert(address as u32);
                    address = self.lock_region(address).end;
                }
            }
            0x81 | 0x20 | 0x52 | 0xd8 => {
                let size = match command {
                    0x81 => self.page(),
                    0x20 => chip::SECTOR,
                    0x52 => 32768,
                    _ => chip::BLOCK,
                };
                let base = self.address as usize / size * size;
                if self.protects(base..base + size) {
                    self.refuse();
                } else {
                    self.erase(base..base + size, storage);
                    self.start(command);
                }
            }
            0xc7 | 0x60 => {
                if self.protects(0..self.capacity) {
                    self.refuse();
                } else {
                    self.erase(0..storage.len(), storage);
                    self.start(command);
                }
            }
            0x44 => {
                if let Some(register) = self.security_register(self.address)
                    && !self.security_locked(&register)
                {
                    // A GD25Q16C erases its four registers together.
                    let erased = match self.maker() {
                        chip::Maker::GigaDevice => 0..self.security.len(),
                        _ => register,
                    };
                    if let Some(data) = self.security.get_mut(erased) {
                        data.fill(0xff);
                    }
                    self.start(command);
                }
            }
            0x02 | 0x42 if self.page_data => self.start(command),
            0x02 if self.write_count > 0 => self.refuse(),
            _ => {}
        }
    }

    /// A program or erase met protected bytes. Only the P25Q16H drops WEL then.
    fn refuse(&mut self) {
        self.wel &= self.maker() != chip::Maker::Puya;
    }

    fn erase(&mut self, range: std::ops::Range<usize>, storage: &mut [u8]) {
        let range = range.start.min(storage.len())..range.end.min(storage.len());
        if storage[range.clone()].iter().any(|&byte| byte != 0xff) {
            self.remember_erased(range.start, &storage[range.clone()]);
            storage[range].fill(0xff);
            self.modification_generation = self.modification_generation.wrapping_add(1);
        }
    }

    /// The busy time of an operation that CS starts.
    fn start(&mut self, command: u8) {
        self.operation = command;
        self.wel = false;
        self.busy_until = self.after(self.duration(command));
    }
    fn after(&self, us: u64) -> u64 {
        self.now
            .saturating_add(self.ticks_per_us.saturating_mul(us))
    }

    /// What 66h and 99h do. The nonvolatile registers stay. An operation that the reset
    /// stops has changed the whole array already, where the data sheets promise nothing.
    fn software_reset(&mut self) {
        let erasing = self.suspended.map_or(
            self.now < self.busy_until && self.operation != 0x02,
            |(_, operation)| operation != 0x02,
        );
        self.busy_until = self.after(self.reset_time(erasing));
        self.sr = self.stored;
        self.continuous = false;
        self.continuous_lanes = 0;
        self.wel = false;
        self.volatile_enable = false;
        self.power_down = false;
        self.high_performance = false;
        self.suspended = None;
        self.unlocked.clear();
        self.wrap = 0;
    }

    /// The supply of the device fails and returns.
    pub fn power_cycle(&mut self) {
        // A status register lock of one time programmable bits lasts.
        if self.maker() == chip::Maker::Winbond || self.stored[0] & 0x80 == 0 {
            self.stored[1] &= !1;
        }
        self.software_reset();
        self.reset_armed = false;
        self.busy_until = self.now;
    }

    fn suspend(&mut self) {
        if matches!(self.operation, 0x02 | 0x20 | 0x52 | 0xd8 | 0x81)
            && self.now < self.busy_until
            && self.suspended.is_none()
        {
            self.suspended = Some((self.busy_until - self.now, self.operation));
            self.busy_until = self.after(self.suspend_latency());
        }
    }
    fn resume(&mut self) {
        if let Some((rest, operation)) = self.suspended.take() {
            self.operation = operation;
            self.busy_until = self.now.saturating_add(rest);
        }
    }
    /// Commands that a suspended operation shuts out.
    fn blocked_by_suspend(&self, command: u8) -> bool {
        match self.suspended {
            None => false,
            Some((_, operation)) => {
                matches!(
                    command,
                    0x01 | 0x31 | 0x11 | 0x20 | 0x52 | 0xd8 | 0x81 | 0xc7 | 0x60 | 0x44
                ) || operation == 0x02 && matches!(command, 0x02 | 0x32 | 0xa2 | 0x42)
            }
        }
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
            0xeb | 0xe7 if self.wrap != 0 => usize::from(self.wrap),
            0x03 | 0x0b | 0x3b | 0x6b | 0xbb | 0xeb | 0xe7 => {
                if command == self.command {
                    self.capacity.min(1 << 24)
                } else {
                    self.capacity
                }
            }
            0x9f => 3,
            0x90 | 0x92 | 0x94 => 2,
            0x4b => self.unique_id_bytes(),
            0x48 => self.security_register(self.address).map_or(1, |r| r.len()),
            0x5a => 256,
            _ => 1,
        }
    }
    fn read_byte(&mut self, storage: &[u8]) -> u8 {
        let index = self.read_index;
        let period = self.read_period();
        self.read_index = (index + 1) % period;
        let (command, _) = self.decoded_command();
        if matches!(command, 0x6b | 0xeb | 0xe7 | 0x94) && !self.quad_enabled() {
            return 0xff;
        }
        match command {
            0xeb | 0xe7 if self.wrap != 0 => {
                let base = self.address as usize / period * period;
                let offset = (self.address as usize + index) % period;
                storage.get(base + offset).copied().unwrap_or(0xff)
            }
            0x03 | 0x0b | 0x3b | 0x6b | 0xbb | 0xeb | 0xe7 => storage
                .get((self.address as usize + index) % period)
                .copied()
                .unwrap_or(0xff),
            0x48 => self
                .security_register(self.address)
                .and_then(|r| {
                    let offset = (self.address as usize + index) % r.len();
                    self.security.get(r.start + offset).copied()
                })
                .unwrap_or(0xff),
            0x5a => self.sfdp((self.address as usize + index) % period),
            0x3d => u8::from(self.region_locked(self.address as usize)),
            0x25 if self.now >= self.busy_until => 0,
            0x05 => self.status(1),
            0x35 => self.status(2),
            0x15 => self.status(3),
            0x9f => self.jedec_id[index % 3],
            0x90 | 0x92 | 0x94 => {
                [self.jedec_id[0], self.device_id()][(self.address as usize + index) % 2]
            }
            0x4b => self.unique_id_byte(index),
            0xab => self.device_id(),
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
                    if matches!(command, 0x92 | 0x94) {
                        self.address = value >> 8;
                    } else if command == 0x77 {
                        self.wrap = if value & 0x10 != 0 {
                            0
                        } else {
                            8 << (value >> 5 & 3)
                        };
                    } else if matches!(command, 0xbb | 0xeb | 0xe7) {
                        self.address = value >> 8;
                        self.continuous_word = command == 0xe7;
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
                        0x0b | 0x3b | 0x6b | 0xeb | 0xe7 | 0x94 => Phase::Dummy(match command {
                            0xeb | 0x94 => 16,
                            0x6b => 32,
                            0x3b => 16,
                            _ => 8,
                        }),
                        0x5a | 0x48 => Phase::Dummy(8),
                        0x02 | 0x42 => Phase::Input,
                        0x20 | 0x52 | 0xd8 | 0x81 | 0x44 | 0x36 | 0x39 | 0x77 | 0xa3 => {
                            self.high_performance |= command == 0xa3;
                            Phase::Ignore
                        }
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
        self.reset_armed &= command == 0x99;
        let busy = self.now < self.busy_until
            && !matches!(command, 5 | 0x35 | 0x15 | 0x25 | 0x75 | 0xb0 | 0x66 | 0x99);
        let asleep = self.power_down && !matches!(command, 0xab | 0x66 | 0x99);
        self.accepted = !busy && !asleep && !self.blocked_by_suspend(command);
        if !self.accepted {
            self.phase = Phase::Ignore;
            return;
        }
        if !self.knows(command) {
            self.unsupported_count += 1;
            self.last_unsupported = Some(command);
            self.phase = Phase::Ignore;
            return;
        }
        let (_, width) = self.decoded_command();
        self.phase = match command {
            _ if width != 0 => Phase::Address(width, 0),
            0x4b => Phase::Dummy(32),
            0x9f | 0x05 | 0x35 | 0x15 => Phase::Read,
            0x25 if self.maker() == chip::Maker::Puya => Phase::Dummy(1),
            0x50 => {
                self.volatile_enable = true;
                Phase::Ignore
            }
            0x75 | 0xb0 => {
                self.suspend();
                Phase::Ignore
            }
            0x7a | 0x30 => {
                self.resume();
                Phase::Ignore
            }
            0xab => {
                self.power_down = false;
                self.high_performance = false;
                Phase::Dummy(24)
            }
            0x01 | 0x31 | 0x11 => Phase::Input,
            0x06 => {
                self.wel = true;
                Phase::Ignore
            }
            0x04 => {
                self.wel = false;
                self.volatile_enable = false;
                Phase::Ignore
            }
            0xb9 => {
                self.power_down = true;
                self.high_performance = false;
                Phase::Ignore
            }
            0x66 => {
                self.reset_armed = true;
                Phase::Ignore
            }
            0x99 => {
                if self.reset_armed {
                    self.software_reset();
                }
                self.reset_armed = false;
                Phase::Ignore
            }
            0xff | 0xc7 | 0x60 | 0x7e | 0x98 => {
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
        let wrap = match command {
            0x02 | 0x42 => self.page(),
            _ => {
                // Status writes ignore bytes after the second register.
                if let Some(input) = self.status_input.get_mut(self.write_count) {
                    *input = byte;
                    self.write_count += 1;
                }
                return;
            }
        };
        let base = self.address as usize & !(wrap - 1);
        let address = base + ((self.address as usize + self.write_count) & (wrap - 1));
        let quad = matches!(self.command, 0x32 | 0x38);
        if self.wel
            && command == 0x02
            && (!quad || self.quad_enabled())
            && !self.protects(base..base + wrap)
        {
            self.page_data = true;
            self.program(address, byte, storage);
        } else if self.wel
            && command == 0x42
            && let Some(register) = self.security_register(self.address)
            && !self.security_locked(&register)
        {
            self.page_data = true;
            self.security.resize(2048, 0xff);
            self.security[register.start + address % register.len()] &= byte;
        }
        self.write_count = (self.write_count + 1) & (wrap - 1);
    }
    fn program(&mut self, address: usize, byte: u8, storage: &mut [u8]) {
        let Some(&cell) = storage.get(address) else {
            return;
        };
        let programmed = cell & byte;
        if programmed != cell {
            let base = address & !7;
            if let Some(lines) = &mut self.changed_lines
                && let Some(line) = storage.get(base..base + 8)
            {
                lines
                    .entry(base as u32)
                    .or_insert_with(|| line.try_into().unwrap());
            }
            storage[address] = programmed;
            self.modification_generation = self.modification_generation.wrapping_add(1);
        }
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
    use crate::state::RestoreState;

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
            assert_eq!(data[1], 255);
            f.sr[0] |= 0x40;
            transaction(&mut f, &mut data, &[opcode, 0, 0, 1, 42]);
            assert_eq!(data[1], 42);
        }
    }
    #[test]
    fn quad_page_program_needs_qe() {
        for chip in [GD25Q16C, P25Q16H] {
            let (mut f, mut data) = erased(chip);
            write(&mut f, &mut data, &[0x32, 0, 0, 0, 0]);
            assert_eq!(data[0], 0xff);
            write(&mut f, &mut data, &[0x01, 0, 2]);
            write(&mut f, &mut data, &[0x32, 0, 0, 0, 0]);
            assert_eq!(data[0], 0);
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
        let sfdp = transaction(&mut f, &mut data, &[0x5a, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&sfdp[5..], b"SFDP");
        transaction(&mut f, &mut data, &[0xb9]);
        let asleep = transaction(&mut f, &mut data, &[0x9f, 0]);
        assert_eq!(asleep[1], 0);
        let release = transaction(&mut f, &mut data, &[0xab, 0, 0, 0, 0]);
        assert_eq!(release[4], 0x14);
    }

    #[test]
    fn quad_array_read_requires_qe() {
        let mut f = SpiNor::chip(GD25Q16C);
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
        transaction(&mut f, &mut data, &[0x01, 0, 2]);
        assert_eq!(read_quad(&mut f, &mut data), 0x42);
    }
    const GD25Q16C: FlashChip = FlashChip {
        bytes: 1 << 21,
        jedec: [0xc8, 0x40, 0x15],
    };
    const P25Q16H: FlashChip = FlashChip {
        bytes: 1 << 21,
        jedec: [0x85, 0x60, 0x15],
    };
    fn erased(chip: FlashChip) -> (SpiNor, Vec<u8>) {
        let mut f = SpiNor::chip(chip);
        f.set_time(1, 1);
        (f, vec![0xff; chip.bytes])
    }
    fn wait(f: &mut SpiNor) {
        f.set_time(f.busy_until, 1);
    }
    /// Sends WREN and the command, and waits until the device is ready.
    fn write(f: &mut SpiNor, data: &mut [u8], bytes: &[u8]) {
        transaction(f, data, &[0x06]);
        transaction(f, data, bytes);
        wait(f);
    }

    #[test]
    fn identity_follows_the_chip() {
        for (chip, device, uid) in [
            (FlashChip::winbond(1 << 21), 0x14, 8),
            (FlashChip::winbond(1 << 22), 0x15, 8),
            (GD25Q16C, 0x14, 16),
            (P25Q16H, 0x14, 16),
        ] {
            let (mut f, mut data) = erased(chip);
            let id = transaction(&mut f, &mut data, &[0x9f, 0, 0, 0]);
            assert_eq!(&id[1..], &chip.jedec);
            let id = transaction(&mut f, &mut data, &[0x90, 0, 0, 1, 0, 0]);
            assert_eq!(&id[4..], &[device, chip.jedec[0]]);
            let id = transaction(&mut f, &mut data, &[0xab, 0, 0, 0, 0]);
            assert_eq!(id[4], device);
            let id = transaction(&mut f, &mut data, &[vec![0x4b], vec![0; 20]].concat());
            assert_eq!(id[5] == id[5 + 8], uid == 8);
        }
    }

    #[test]
    fn sfdp_describes_the_array() {
        for (chip, headers) in [
            (FlashChip::winbond(1 << 21), 0),
            (FlashChip::winbond(1 << 24), 0),
            (GD25Q16C, 1),
            (P25Q16H, 1),
        ] {
            let (mut f, mut data) = erased(chip);
            let out = transaction(&mut f, &mut data, &[vec![0x5a], vec![0; 4 + 256]].concat());
            let sfdp = &out[5..];
            assert_eq!(sfdp[6], headers);
            let table = usize::from(sfdp[12]);
            let bits = u32::from_le_bytes(sfdp[table + 4..table + 8].try_into().unwrap());
            assert_eq!(bits as usize + 1, chip.bytes * 8);
            assert_eq!(
                &sfdp[table + 28..table + 34],
                &[12, 0x20, 15, 0x52, 16, 0xd8]
            );
            if headers == 1 {
                assert_eq!(sfdp[16], chip.jedec[0]);
            }
        }
    }

    /// Winbond has 31h and 11h. The GD25Q16C writes both registers with 01h, and a 01h with
    /// one byte clears QE and CMP there.
    #[test]
    fn status_writes_differ() {
        let (mut f, mut data) = erased(FlashChip::winbond(1 << 21));
        assert_eq!((f.status(2), f.status(3)), (2, 0x60));
        write(&mut f, &mut data, &[0x31, 0x40]);
        write(&mut f, &mut data, &[0x11, 0]);
        assert_eq!((f.status(2), f.status(3)), (0x42, 0));
        write(&mut f, &mut data, &[0x01, 4]);
        assert_eq!((f.status(1), f.status(2)), (4, 0x42));

        let (mut f, mut data) = erased(GD25Q16C);
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x31, 2]);
        assert_eq!((f.status(2), f.last_unsupported), (0, Some(0x31)));
        write(&mut f, &mut data, &[0x01, 0, 0x42]);
        assert_eq!(f.status(2), 0x42);
        write(&mut f, &mut data, &[0x01, 0]);
        assert_eq!(f.status(2), 0);

        let (mut f, mut data) = erased(P25Q16H);
        write(&mut f, &mut data, &[0x01, 0, 2]);
        write(&mut f, &mut data, &[0x31, 0x80]);
        assert_eq!((f.status(2), f.status(3)), (2, 0x80));
        let bytes: Vec<u8> = (0..512).map(|i| (i / 2) as u8).collect();
        write(
            &mut f,
            &mut data,
            &[vec![0x02, 0, 0x10, 0], bytes.clone()].concat(),
        );
        assert_eq!(data[0x1000..0x1200], bytes);
    }

    #[test]
    fn a_volatile_status_write_lasts_until_the_reset() {
        let (mut f, mut data) = erased(GD25Q16C);
        transaction(&mut f, &mut data, &[0x50]);
        transaction(&mut f, &mut data, &[0x01, 0x1c, 2]);
        assert_eq!((f.status(1), f.status(2)), (0x1c, 2));
        transaction(&mut f, &mut data, &[0x66]);
        transaction(&mut f, &mut data, &[0x99]);
        assert_eq!((f.status(1), f.status(2)), (1, 0));
        wait(&mut f);
        // A command between the two disarms the reset.
        write(&mut f, &mut data, &[0x01, 0x1c, 2]);
        transaction(&mut f, &mut data, &[0x06]);
        transaction(&mut f, &mut data, &[0x66]);
        transaction(&mut f, &mut data, &[0x05, 0]);
        transaction(&mut f, &mut data, &[0x99]);
        assert!(f.write_enabled());
    }

    /// W25Q16JV §7.1.4, GD25Q16C table 1.0, P25Q16H table 1.
    #[test]
    fn block_protection_covers_the_documented_range() {
        let kib = 1024;
        for (sr1, sr2, protected) in [
            (0x04u8, 0u8, 2048 * kib - 64 * kib..2048 * kib),
            (0x10, 0, 1536 * kib..2048 * kib),
            (0x14, 0, 1024 * kib..2048 * kib),
            (0x24, 0, 0..64 * kib),
            (0x34, 0, 0..1024 * kib),
            (0x18, 0, 0..2048 * kib),
            (0x44, 0, 2044 * kib..2048 * kib),
            (0x6c, 0, 0..16 * kib),
            (0x50, 0, 2016 * kib..2048 * kib),
            (0x04, 0x40, 0..2048 * kib - 64 * kib),
            (0x64, 0x40, 4 * kib..2048 * kib),
            (0x00, 0x40, 0..2048 * kib),
            (0x1c, 0x40, 0..0),
        ] {
            for chip in [FlashChip::winbond(1 << 21), GD25Q16C, P25Q16H] {
                let (mut f, mut data) = erased(chip);
                write(&mut f, &mut data, &[0x01, sr1, sr2]);
                for address in (0..chip.bytes).step_by(4 * kib) {
                    assert_eq!(
                        f.protects(address..address + 256),
                        protected.contains(&address),
                        "{chip:?} {sr1:02x} {sr2:02x} {address:06x}"
                    );
                }
                let Some(inside) = protected.clone().next() else {
                    continue;
                };
                let address = (inside as u32).to_be_bytes();
                let program = [0x02, address[1], address[2], address[3], 0];
                write(&mut f, &mut data, &program);
                assert_eq!(data[inside], 0xff);
                // Only the P25Q16H drops WEL although it changed nothing.
                assert_eq!(f.write_enabled(), chip != P25Q16H);
                data[inside] = 0;
                write(
                    &mut f,
                    &mut data,
                    &[0x20, address[1], address[2], address[3]],
                );
                write(&mut f, &mut data, &[0xc7]);
                assert_eq!(data[inside], 0);
            }
        }
    }

    #[test]
    fn the_status_lock_lasts_until_power_returns() {
        for chip in [FlashChip::winbond(1 << 21), GD25Q16C, P25Q16H] {
            let (mut f, mut data) = erased(chip);
            write(&mut f, &mut data, &[0x01, 0x04, 0x03]);
            write(&mut f, &mut data, &[0x01, 0x00, 0x02]);
            assert_eq!(f.status(1) & 0x7c, 4);
            f.power_cycle();
            write(&mut f, &mut data, &[0x01, 0x00, 0x02]);
            assert_eq!(f.status(1), 0);
        }
    }

    #[test]
    fn winbond_locks_sectors_and_blocks() {
        let (mut f, mut data) = erased(FlashChip::winbond(1 << 21));
        write(&mut f, &mut data, &[0x11, 4]);
        write(&mut f, &mut data, &[0x02, 0, 0x10, 0, 0]);
        assert_eq!(data[0x1000], 0xff, "every block starts locked");
        write(&mut f, &mut data, &[0x39, 0, 0x10, 0]);
        for (address, locked) in [(0x0f, 1), (0x10, 0), (0x20, 1)] {
            let out = transaction(&mut f, &mut data, &[0x3d, 0, address, 0, 0]);
            assert_eq!(out[4], locked);
        }
        write(&mut f, &mut data, &[0x02, 0, 0x10, 0, 0]);
        assert_eq!(data[0x1000], 0);
        write(&mut f, &mut data, &[0x52, 0, 0, 0]);
        assert_eq!(data[0x1000], 0, "a locked sector holds the block erase");
        write(&mut f, &mut data, &[0x98]);
        write(&mut f, &mut data, &[0xc7]);
        assert_eq!(data[0x1000], 0xff);
        write(&mut f, &mut data, &[0x36, 0x12, 0x34, 0x56]);
        write(&mut f, &mut data, &[0x02, 0x12, 0xff, 0, 0]);
        assert_eq!(data[0x12ff00], 0xff, "the lock covers 64 KiB");
        write(&mut f, &mut data, &[0x98]);
        write(&mut f, &mut data, &[0x7e]);
        write(&mut f, &mut data, &[0x02, 0x12, 0xff, 0, 0]);
        assert_eq!(data[0x12ff00], 0xff);
    }

    #[test]
    fn security_registers_stay_apart_from_the_array() {
        for (chip, first, second, lock) in [
            (FlashChip::winbond(1 << 21), 0x10u8, 0x20u8, 0x0a),
            (GD25Q16C, 0x01, 0x02, 0x04),
            (P25Q16H, 0x10, 0x20, 0x0a),
        ] {
            let (mut f, mut data) = erased(chip);
            let read = |f: &mut SpiNor, data: &mut [u8], register, offset| {
                transaction(f, data, &[0x48, 0, register, offset, 0, 0])[5]
            };
            write(&mut f, &mut data, &[0x42, 0, first, 3, 0x5a]);
            write(&mut f, &mut data, &[0x42, 0, second, 3, 0xa5]);
            assert!(data.iter().all(|&byte| byte == 0xff));
            assert_eq!(read(&mut f, &mut data, first, 3), 0x5a);
            assert_eq!(read(&mut f, &mut data, second, 3), 0xa5);
            write(&mut f, &mut data, &[0x44, 0, second, 0]);
            assert_eq!(read(&mut f, &mut data, second, 3), 0xff);
            let other = if chip == GD25Q16C { 0xff } else { 0x5a };
            assert_eq!(read(&mut f, &mut data, first, 3), other);
            write(&mut f, &mut data, &[0x42, 0, first, 4, 0x11]);
            write(&mut f, &mut data, &[0x01, 0, lock]);
            write(&mut f, &mut data, &[0x01, 0, 2]);
            assert_eq!(f.status(2) & lock, lock, "a lock bit cannot return to zero");
            write(&mut f, &mut data, &[0x44, 0, first, 0]);
            write(&mut f, &mut data, &[0x42, 0, first, 4, 0]);
            assert_eq!(read(&mut f, &mut data, first, 4), 0x11);
        }
    }

    #[test]
    fn a_suspended_erase_lets_other_commands_run() {
        for (chip, erase_bit, program_bit) in [
            (FlashChip::winbond(1 << 21), 0x80, 0x80),
            (GD25Q16C, 0x80, 0x80),
            (P25Q16H, 0x80, 0x04),
        ] {
            let (mut f, mut data) = erased(chip);
            data[0x20000] = 0x42;
            transaction(&mut f, &mut data, &[0x06]);
            transaction(&mut f, &mut data, &[0x20, 0, 0, 0]);
            let end = f.busy_until;
            f.set_time(1001, 1);
            let rest = end - 1001;
            transaction(&mut f, &mut data, &[0x75]);
            assert_eq!(f.status(2) & 0x84, erase_bit);
            assert_eq!(f.status(1) & 1, 1);
            wait(&mut f);
            let out = transaction(&mut f, &mut data, &[0x03, 2, 0, 0, 0]);
            assert_eq!(out[4], 0x42);
            write(&mut f, &mut data, &[0x20, 2, 0, 0]);
            assert_eq!(data[0x20000], 0x42, "no second erase");

            transaction(&mut f, &mut data, &[0x02, 2, 0, 0, 2]);
            assert_eq!(data[0x20000], 2);
            wait(&mut f);
            transaction(&mut f, &mut data, &[0x7a]);
            assert_eq!(f.status(2) & 0x84, 0);
            assert_eq!(f.busy_until - f.now, rest);
            wait(&mut f);

            transaction(&mut f, &mut data, &[0x06]);
            transaction(&mut f, &mut data, &[0x02, 2, 1, 0, 2]);
            transaction(&mut f, &mut data, &[0x75]);
            assert_eq!(f.status(2) & 0x84, program_bit);
            f.validate_restored().unwrap();
        }
    }

    #[test]
    fn burst_with_wrap_repeats_a_section() {
        let (mut f, mut data) = erased(FlashChip::winbond(1 << 21));
        for (index, byte) in data.iter_mut().enumerate() {
            *byte = index as u8;
        }
        for (wrap, expected) in [
            (0x00, [0x16, 0x17, 0x10, 0x11]),
            (0x10, [0x16, 0x17, 0x18, 0x19]),
        ] {
            f.set_selected(true, &mut data);
            f.shift(0x77, 8, 1, LineLevels::default(), &mut data);
            f.shift(wrap, 32, 4, LineLevels::default(), &mut data);
            f.set_selected(false, &mut data);
            f.set_selected(true, &mut data);
            f.shift(0xeb, 8, 1, LineLevels::default(), &mut data);
            f.shift(0x0000_16ff, 32, 4, LineLevels::default(), &mut data);
            f.shift(0, 16, 4, LineLevels::default(), &mut data);
            let out = f.shift(0, 32, 4, LineLevels::default(), &mut data);
            assert_eq!(out.to_be_bytes(), expected);
            f.set_selected(false, &mut data);
        }
    }
}
