//! ATmega328P TWI (2-wire serial interface, I2C-compatible).
//!
//! Register addresses (data memory):
//!   TWBR  = 0xB8 (bit rate generator)
//!   TWSR  = 0xB9 (status: `TWS[7:3]` status code, `TWPS[1:0]` prescaler)
//!   TWAR  = 0xBA (slave address: `TWA[6:0]`, TWGCE bit 0)
//!   TWDR  = 0xBB (data / address shift register)
//!   TWCR  = 0xBC (control: TWINT, TWEA, TWSTA, TWSTO, TWWC, TWEN, -, TWIE)
//!   TWAMR = 0xBD (slave address mask: `TWAM[7:1]`)
//!
//! Master operation model (virtual time):
//!   A TWI bus operation is started when firmware writes TWCR with TWINT=1
//!   (write-1-to-clear) together with the appropriate control bits while
//!   TWEN=1. Writing 1 to TWINT clears it, releasing the bus to perform the
//!   next action. The action takes a deterministic number of SCL clocks to
//!   complete, after which TWINT is set again and TWSR holds the status code
//!   for the completed action. If TWIE and the global interrupt enable are
//!   set while TWINT is set, the TWI interrupt (TWI_vect) is requested.
//!
//!   START condition (TWSTA + TWINT cleared) → 0x08 (or 0x10 for a repeated
//!   START, i.e. a START issued while the bus is already owned).
//!   Loading SLA+W into TWDR and clearing TWINT transmits it → 0x18 (ACK) or
//!   0x20 (NACK). Data byte transmit → 0x28 (ACK) / 0x30 (NACK). SLA+R →
//!   0x40 (ACK) / 0x48 (NACK). Master receive → 0x50 (data + ACK returned to
//!   slave when TWEA=1) / 0x58 (data + NACK when TWEA=0). TWSTO transmits a
//!   STOP condition and releases the bus (TWINT is NOT set after STOP).
//!
//! Slave transfers stop at each TWINT boundary so that firmware can select
//! the next ACK or supply TWDR before another clock is scheduled.

/// TWI interrupt vector (0-indexed). ATmega328P TWI is at flash word address
/// 0x0030, i.e. vector number 24 (`vector_num * 2 = 0x30`).
pub const TWI_VECT: u32 = 24;

// TWCR bit positions
const TWINT: u8 = 7; // TWI Interrupt Flag (write-1-to-clear)
const TWEA: u8 = 6; // TWI Enable Acknowledge
const TWSTA: u8 = 5; // TWI START Condition
const TWSTO: u8 = 4; // TWI STOP Condition
const TWWC: u8 = 3; // TWI Write Collision (read-only flag)
const TWEN: u8 = 2; // TWI Enable
const TWIE: u8 = 0; // TWI Interrupt Enable

/// Mask for the status-code bits (TWS[7:3]) within TWSR.
const TWS_MASK: u8 = 0xF8;
/// Mask for the prescaler bits (TWPS[1:0]) within TWSR.
const TWPS_MASK: u8 = 0x03;

/// Bus idle / no relevant state. Read when TWINT is not set.
pub const TW_NO_INFO: u8 = 0xF8;
/// A START condition has been transmitted.
pub const TW_START: u8 = 0x08;
/// A repeated START condition has been transmitted.
pub const TW_REP_START: u8 = 0x10;

// Master Transmitter mode
/// SLA+W transmitted, ACK received.
pub const TW_MT_SLA_ACK: u8 = 0x18;
/// SLA+W transmitted, NACK received.
pub const TW_MT_SLA_NACK: u8 = 0x20;
/// Data byte transmitted, ACK received.
pub const TW_MT_DATA_ACK: u8 = 0x28;
/// Data byte transmitted, NACK received.
pub const TW_MT_DATA_NACK: u8 = 0x30;

// Master Receiver mode
/// SLA+R transmitted, ACK received.
pub const TW_MR_SLA_ACK: u8 = 0x40;
/// SLA+R transmitted, NACK received.
pub const TW_MR_SLA_NACK: u8 = 0x48;
/// Data byte received, ACK returned to slave.
pub const TW_MR_DATA_ACK: u8 = 0x50;
/// Data byte received, NACK returned to slave.
pub const TW_MR_DATA_NACK: u8 = 0x58;

/// Result of a bus partner responding to a master action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TwiResponse {
    /// Slave acknowledged.
    Ack,
    /// Slave did not acknowledge.
    Nack,
}

/// Model of the components on the TWI bus, injected for deterministic testing.
///
/// The default implementation models an empty bus (every address NACKs and
/// reads return 0xFF, mirroring an idle pulled-up SDA line).
pub trait I2cBus {
    /// Called when the master transmits SLA+W (a write address). `addr` is the
    /// 7-bit slave address. Returns whether a slave acknowledges.
    fn on_address_write(&mut self, addr: u8) -> TwiResponse;

    /// Called when the master transmits SLA+R (a read address). `addr` is the
    /// 7-bit slave address. Returns whether a slave acknowledges.
    fn on_address_read(&mut self, addr: u8) -> TwiResponse;

    /// Called when the master transmits a data byte (after an addressed write).
    /// Returns whether the slave acknowledges the byte.
    fn on_data_write(&mut self, data: u8) -> TwiResponse;

    /// Called when the master clocks in a data byte (after an addressed read).
    /// `master_ack` is true when the master will ACK the byte (TWEA set),
    /// indicating it wants more data. Returns the data byte driven by the slave.
    fn on_data_read(&mut self, master_ack: bool) -> u8;
}

/// A simple register-file slave model useful for tests: a single 7-bit
/// address, an internal byte vector, and an auto-incrementing pointer.
///
/// Behaves like a typical I2C register-file component (e.g. an EEPROM or sensor):
///   * After SLA+W, the first data byte sets the register pointer; each
///     subsequent data byte is stored at `mem[ptr]` and `ptr` post-increments.
///   * After SLA+R, each clocked-in byte is read from `mem[ptr]` and `ptr`
///     post-increments. SLA+R does **not** reset the pointer, so the firmware's
///     selected register (set by a preceding write) is honoured. This models
///     the common `SLA+W → reg-addr → repeated START → SLA+R` read sequence.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MemSlave {
    addr: u8,
    mem: Vec<u8>,
    ptr: usize,
    /// True until the first data byte after an SLA+W is consumed as the
    /// register pointer. Reset on each addressed write.
    expect_pointer: bool,
    /// Bytes written by the master during the current transaction (including
    /// the register-pointer byte), in order.
    pub written: Vec<u8>,
}

impl MemSlave {
    /// Create a slave at `addr` (7-bit) backed by `mem`.
    pub fn new(addr: u8, mem: Vec<u8>) -> Self {
        Self {
            addr: addr & 0x7F,
            mem,
            ptr: 0,
            expect_pointer: false,
            written: Vec::new(),
        }
    }

    /// Read-only view of the backing memory (for test assertions).
    pub fn mem(&self) -> &[u8] {
        &self.mem
    }
}

impl I2cBus for MemSlave {
    fn on_address_write(&mut self, addr: u8) -> TwiResponse {
        if addr == self.addr {
            self.written.clear();
            // The next data byte selects the register pointer.
            self.expect_pointer = true;
            TwiResponse::Ack
        } else {
            TwiResponse::Nack
        }
    }

    fn on_address_read(&mut self, addr: u8) -> TwiResponse {
        // SLA+R must NOT reset the pointer: reads continue from the register
        // selected by a preceding write, matching real register-file components.
        if addr == self.addr {
            TwiResponse::Ack
        } else {
            TwiResponse::Nack
        }
    }

    fn on_data_write(&mut self, data: u8) -> TwiResponse {
        self.written.push(data);
        if self.expect_pointer {
            // First byte after SLA+W is the register pointer.
            self.ptr = data as usize;
            self.expect_pointer = false;
        } else if let Some(cell) = self.mem.get_mut(self.ptr) {
            // Subsequent bytes are stored at the pointer, which post-increments.
            *cell = data;
            self.ptr = self.ptr.wrapping_add(1);
        } else {
            // Out-of-range write: advance the pointer but drop the byte.
            self.ptr = self.ptr.wrapping_add(1);
        }
        TwiResponse::Ack
    }

    fn on_data_read(&mut self, _master_ack: bool) -> u8 {
        let byte = self.mem.get(self.ptr).copied().unwrap_or(0xFF);
        self.ptr = self.ptr.wrapping_add(1);
        byte
    }
}

/// A bus model that NACKs every address (no components present).
#[derive(Debug, Default, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct EmptyBus;

impl I2cBus for EmptyBus {
    fn on_address_write(&mut self, _addr: u8) -> TwiResponse {
        TwiResponse::Nack
    }
    fn on_address_read(&mut self, _addr: u8) -> TwiResponse {
        TwiResponse::Nack
    }
    fn on_data_write(&mut self, _data: u8) -> TwiResponse {
        TwiResponse::Nack
    }
    fn on_data_read(&mut self, _master_ack: bool) -> u8 {
        0xFF
    }
}

mod line;
use crate::gpio::Pins;
use mimop::components::i2c_bus::{Event, Owner, Reply};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
enum Slave {
    #[default]
    Idle,
    Receiver,
    General,
    Transmitter,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrTwi {
    clock: u32,
    twbr: u8,
    twps: u8,
    status: u8,
    twar: u8,
    twdr: u8,
    twamr: u8,
    twcr_ctrl: u8,
    twint: bool,
    countdown: u64,
    pub(crate) line: Box<line::Line>,
}
impl Default for AvrTwi {
    fn default() -> Self {
        Self::new()
    }
}
impl AvrTwi {
    pub fn new() -> Self {
        Self {
            clock: 16_000_000,
            twbr: 0,
            twps: 0,
            status: TW_NO_INFO,
            twar: 0xfe,
            twdr: 0xff,
            twamr: 0,
            twcr_ctrl: 0,
            twint: false,
            countdown: u64::MAX,
            line: Box::default(),
        }
    }
    pub fn reset(&mut self) {
        // Abort an uncommitted EEPROM page without generating STOP.
        self.abort();
        let mut fresh = Self::new();
        std::mem::swap(&mut fresh.line, &mut self.line);
        *self = fresh;
    }
    fn abort(&mut self) {
        self.line.bus.port.start();
        self.line.bus.release();
        self.line.hosts.clear();
        self.line.slave = Slave::Idle;
        self.countdown = u64::MAX;
    }
    #[inline]
    pub(crate) fn external_transfer(&self) -> bool {
        !self.line.hosts.is_empty()
    }
    pub fn next_event_in(&self) -> u64 {
        self.countdown
    }
    pub fn tick_idle(&self) -> bool {
        self.countdown == u64::MAX
    }
    pub fn is_busy(&self) -> bool {
        !self.tick_idle()
    }
    /// Override master phase timing for register fixtures.
    pub fn set_action_cycles(&mut self, cycles: u32) {
        self.line.action_cycles = Some(cycles.max(1))
    }
    /// SDA and SCL on PC4 and PC5. The pins are open-drain and the bus has pull-up resistors. SCL
    /// is low while TWINT stretches it, and SDA is low after START; the bits of a transfer do not
    /// show.
    #[inline]
    pub(crate) fn pins(&self) -> Pins {
        const PINS: u8 = 0x30;
        if !self.enabled() {
            return Pins::default();
        }
        let started = matches!(self.status, TW_START | TW_REP_START);
        let holds = self.twint && self.line.bus.owner().is_some();
        let low = u8::from(holds) << 5 | u8::from(holds && started) << 4;
        Pins {
            direction: (PINS, low),
            output: (PINS, 0),
            wires: (PINS, PINS),
        }
    }
    pub(crate) fn enabled(&self) -> bool {
        self.twcr_ctrl & (1 << TWEN) != 0
    }
    fn ack(&self) -> bool {
        self.twcr_ctrl & (1 << TWEA) != 0
    }
    pub fn status(&self) -> u8 {
        self.status
    }
    pub fn twint(&self) -> bool {
        self.twint
    }
    pub fn pending_irq(&self) -> bool {
        self.twint && self.twcr_ctrl & (1 << TWIE) != 0
    }
    fn twcr_value(&self) -> u8 {
        self.twcr_ctrl | ((self.twint as u8) << TWINT)
    }
    fn twsr_value(&self) -> u8 {
        (self.status & TWS_MASK) | self.twps
    }
    fn signal(&mut self, status: u8) {
        self.twint = true;
        self.status = status;
    }

    /// Inject an illegal START or STOP within a byte.
    pub fn bus_error(&mut self) {
        if self.enabled() {
            self.abort();
            self.signal(0);
        }
    }
    /// Supply the winning SLA+R/W byte, or None for loss during data.
    pub fn arbitration_lost(&mut self, winner: Option<u8>) {
        if !self.enabled() {
            return;
        }
        self.abort();
        self.twint = false;
        if let Some(byte) = winner
            && self.slave_event(Event::Address(byte >> 1, byte & 1 != 0)) == Reply::Ack
        {
            self.status += 8;
        } else {
            self.signal(0x38)
        }
    }

    fn slave_event(&mut self, event: Event) -> Reply {
        use Event::*;
        if !self.enabled() || self.twint {
            return Reply::Nack;
        }
        match event {
            Address(addr, read) => {
                let general = addr == 0;
                let matches = if general {
                    !read && self.twar & 1 != 0
                } else {
                    (addr ^ (self.twar >> 1)) & !(self.twamr >> 1) == 0
                };
                if !self.ack() || !matches {
                    return Reply::Nack;
                }
                self.twdr = (addr << 1) | u8::from(read);
                let (phase, status) = if read {
                    (Slave::Transmitter, 0xa8)
                } else if general {
                    (Slave::General, 0x70)
                } else {
                    (Slave::Receiver, 0x60)
                };
                self.line.slave = phase;
                self.signal(status);
            }
            Write(b) if matches!(self.line.slave, Slave::Receiver | Slave::General) => {
                self.twdr = b;
                let base = if self.line.slave == Slave::General {
                    0x90
                } else {
                    0x80
                };
                if !self.ack() {
                    self.line.slave = Slave::Idle;
                    self.signal(base + 8);
                    return Reply::Nack;
                }
                self.signal(base);
            }
            Read if self.line.slave == Slave::Transmitter => return Reply::Byte(self.twdr),
            Ack(ack) if self.line.slave == Slave::Transmitter => {
                if ack && self.ack() {
                    self.signal(0xb8)
                } else {
                    self.line.slave = Slave::Idle;
                    self.signal(if ack { 0xc8 } else { 0xc0 })
                }
            }
            Start | Restart | Stop => {
                if self.line.slave != Slave::Idle {
                    self.line.slave = Slave::Idle;
                    self.signal(0xa0)
                }
            }
            _ => return Reply::Nack,
        }
        Reply::Ack
    }

    fn schedule(&mut self, event: Event) {
        // Deadlines are relative to the last phase boundary, including stretch release.
        if !self.line.hosts.is_empty() {
            self.synchronize(event);
        }
        self.line.bus.schedule(0, event);
        self.countdown = self.line.bus.next_event().unwrap();
    }
    fn period(&self) -> u32 {
        16 + 2 * u32::from(self.twbr) * (1 << (2 * self.twps))
    }
    fn master(&mut self, event: Event) {
        let period = self.period();
        let bus = &mut self.line.bus;
        bus.release();
        bus.claim(Owner::Controller(0), period, 1).unwrap();
        self.schedule(event);
        if let Some(delay) = self.line.action_cycles {
            self.countdown = delay.into()
        }
    }
    #[inline]
    pub fn tick(&mut self, model: &mut dyn I2cBus) -> bool {
        self.advance(1, model)
    }
    #[inline]
    pub fn advance(&mut self, n: u64, model: &mut dyn I2cBus) -> bool {
        if self.tick_idle() {
            return false;
        }
        self.advance_active(n, model)
    }
    // Keep the bus exchange out of the idle peripheral tick loop.
    #[cold]
    #[inline(never)]
    fn advance_active(&mut self, mut n: u64, model: &mut dyn I2cBus) -> bool {
        let mut raised = false;
        while self.is_busy() && n >= self.countdown {
            n -= self.countdown;
            self.countdown = u64::MAX;
            let bus = &mut self.line.bus;
            let event = bus.take_due(bus.next_event().unwrap()).unwrap();
            if bus.owner() == Some(Owner::External) {
                self.host_event(event, model);
                if self.line.hosts.is_empty()
                    && !self.twint
                    && self.twcr_ctrl & (1 << TWSTA) != 0
                    && self.enabled()
                {
                    self.master(Event::Start)
                }
            } else {
                self.compete(event, model)
            }
            raised |= self.twint;
        }
        if self.is_busy() {
            self.countdown -= n
        }
        raised
    }
    fn exchange(&mut self, event: Event, model: &mut dyn I2cBus, ack: bool) -> Reply {
        use Event::*;
        if !self.line.bus.port.is_empty() {
            return self.line.bus.exchange(event);
        }
        let response = match event {
            Address(addr, true) => model.on_address_read(addr),
            Address(addr, false) => model.on_address_write(addr),
            Write(b) => model.on_data_write(b),
            Read => return Reply::Byte(model.on_data_read(ack)),
            _ => return Reply::Ack,
        };
        if response == TwiResponse::Ack {
            Reply::Ack
        } else {
            Reply::Nack
        }
    }
    fn host_ack(&self) -> bool {
        self.line.hosts.iter().any(|h| {
            h.next == Event::Read
                && h.transfer.output.bytes.len() + 1 < h.transfer.request.read as usize
        })
    }
    fn master_event(&mut self, event: Event, model: &mut dyn I2cBus) {
        use Event::*;
        let ack = self.ack();
        let more = self.host_ack();
        let reply = self.exchange(event, model, ack || more);
        self.advance_hosts(event, reply);
        let status = match event {
            Start => TW_START,
            Restart => TW_REP_START,
            Address(_, false) => {
                if reply == Reply::Ack {
                    TW_MT_SLA_ACK
                } else {
                    TW_MT_SLA_NACK
                }
            }
            Address(_, true) => {
                if reply == Reply::Ack {
                    TW_MR_SLA_ACK
                } else {
                    TW_MR_SLA_NACK
                }
            }
            Write(_) => {
                if reply == Reply::Ack {
                    TW_MT_DATA_ACK
                } else {
                    TW_MT_DATA_NACK
                }
            }
            Read => {
                let Reply::Byte(byte) = reply else {
                    unreachable!()
                };
                self.twdr = byte;
                if !ack && more {
                    self.compete(Ack(false), model);
                    return;
                }
                self.line.bus.exchange(Ack(ack));
                self.advance_hosts(Ack(ack), Reply::Ack);
                if ack { TW_MR_DATA_ACK } else { TW_MR_DATA_NACK }
            }
            Stop => {
                self.line.bus.release();
                if let Some(host) = self.line.hosts.first() {
                    self.line
                        .bus
                        .claim(Owner::External, self.clock, host.transfer.request.hz)
                        .unwrap();
                    self.schedule(Start);
                }
                self.twcr_ctrl &= !(1 << TWSTO);
                if self.line.hosts.is_empty()
                    && self.twcr_ctrl & (1 << TWSTA) != 0
                    && self.enabled()
                {
                    self.master(Event::Start);
                }
                return;
            }
            Ack(_) => unreachable!(),
        };
        self.signal(status)
    }
    /// Handle an I/O register read. Returns None for unhandled addresses.
    pub fn io_read(&self, addr: u32) -> Option<u8> {
        match addr {
            0xB8 => Some(self.twbr),
            0xB9 => Some(self.twsr_value()),
            0xBA => Some(self.twar),
            0xBB => Some(self.twdr),
            0xBC => Some(self.twcr_value()),
            0xBD => Some(self.twamr),
            _ => None,
        }
    }

    /// Side-effect-free read (for the system bus snapshot). Identical to
    /// [`Self::io_read`] since TWI reads have no side effects.
    pub fn io_read_raw(&self, addr: u32) -> Option<u8> {
        self.io_read(addr)
    }

    /// Handle an I/O register write. Returns true if the address was handled.
    pub fn io_write(&mut self, addr: u32, value: u8) -> bool {
        match addr {
            0xB8 => {
                self.twbr = value;
                true
            }
            0xB9 => {
                // Only TWPS[1:0] are writable; TWS[7:3] are read-only.
                self.twps = value & TWPS_MASK;
                true
            }
            0xBA => {
                self.twar = value;
                true
            }
            0xBB => {
                if !self.twint {
                    self.twcr_ctrl |= 1 << TWWC;
                } else {
                    self.twdr = value;
                    self.twcr_ctrl &= !(1 << TWWC);
                }
                true
            }
            0xBC => {
                self.write_twcr(value);
                true
            }
            0xBD => {
                self.twamr = value & 0xfe;
                true
            }
            _ => false,
        }
    }

    fn write_twcr(&mut self, value: u8) {
        let previous = self.status;
        let clear = value & (1 << TWINT) != 0;
        self.twcr_ctrl = (value & 0x75) | (self.twcr_ctrl & (1 << TWWC));
        let external = self.line.bus.owner() == Some(Owner::External);
        if !self.enabled() {
            if !external {
                self.abort()
            }
            self.line.slave = Slave::Idle;
            self.twint = false;
            self.status = TW_NO_INFO;
            self.twcr_ctrl &= !(1 << TWSTO);
        } else if !clear || self.is_busy() && !external {
            // Setting TWSTA generates START on a free bus (section 22.9.2).
            if !self.twint
                && !self.is_busy()
                && self.line.bus.owner().is_none()
                && self.twcr_ctrl & (1 << TWSTA) != 0
            {
                self.master(Event::Start);
            }
            return;
        } else {
            self.twint = false;
            self.status = TW_NO_INFO;
            let owned = self.line.bus.owner() == Some(Owner::Controller(0));
            if self.twcr_ctrl & (1 << TWSTO) != 0 {
                if owned {
                    self.master(Event::Stop);
                    return;
                }
                self.twcr_ctrl &= !(1 << TWSTO);
                self.line.slave = Slave::Idle;
            }
            if !external || (self.starting() && self.twcr_ctrl & (1 << TWSTA) != 0) {
                if self.twcr_ctrl & (1 << TWSTA) != 0 {
                    self.master(if owned { Event::Restart } else { Event::Start });
                } else if owned {
                    self.master(match previous {
                        TW_START | TW_REP_START => {
                            Event::Address(self.twdr >> 1, self.twdr & 1 != 0)
                        }
                        TW_MR_SLA_ACK | TW_MR_DATA_ACK | TW_MR_DATA_NACK => Event::Read,
                        _ => Event::Write(self.twdr),
                    });
                }
            }
        }
        if let Some(next) = self.line.bus.held() {
            self.schedule(next)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    // TWCR register address.
    const TWCR_ADDR: u32 = 0xBC;
    const TWDR_ADDR: u32 = 0xBB;
    const TWSR_ADDR: u32 = 0xB9;

    /// Enable TWI and shorten the per-action delay to 1 cycle for fast tests.
    fn new_enabled() -> AvrTwi {
        let mut twi = AvrTwi::new();
        twi.set_action_cycles(1);
        // Write TWEN with no TWINT so we just enable the peripheral.
        twi.io_write(TWCR_ADDR, 1 << TWEN);
        twi
    }

    /// Run `tick` until the in-flight action completes (TWINT set), with a
    /// bounded budget. Panics if it does not complete.
    fn run_action(twi: &mut AvrTwi, model: &mut dyn I2cBus) {
        for _ in 0..1000 {
            if twi.tick(model) {
                return;
            }
            if !twi.is_busy() {
                // No action in flight (e.g. STOP, which sets nothing).
                return;
            }
        }
        panic!("TWI action did not complete");
    }

    /// Issue a START and run it to completion.
    fn do_start(twi: &mut AvrTwi, model: &mut dyn I2cBus) {
        // TWCR = TWINT | TWSTA | TWEN.
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTA) | (1 << TWEN));
        run_action(twi, model);
    }

    /// Load TWDR with `byte` and clock it out (TWCR = TWINT | TWEN [+ TWEA]).
    fn do_transfer(twi: &mut AvrTwi, model: &mut dyn I2cBus, byte: u8, twea: bool) {
        twi.io_write(TWDR_ADDR, byte);
        let mut ctrl = (1 << TWINT) | (1 << TWEN);
        if twea {
            ctrl |= 1 << TWEA;
        }
        twi.io_write(TWCR_ADDR, ctrl);
        run_action(twi, model);
    }

    /// Clock in a received byte in master-receiver mode (no TWDR load).
    fn do_receive(twi: &mut AvrTwi, model: &mut dyn I2cBus, twea: bool) {
        let mut ctrl = (1 << TWINT) | (1 << TWEN);
        if twea {
            ctrl |= 1 << TWEA;
        }
        twi.io_write(TWCR_ADDR, ctrl);
        run_action(twi, model);
    }

    #[test]
    fn reset_values() {
        let twi = AvrTwi::new();
        // TWSR reset = TW_NO_INFO with prescaler 0.
        assert_eq!(twi.io_read(TWSR_ADDR), Some(0xF8));
        // TWDR reset = 0xFF.
        assert_eq!(twi.io_read(TWDR_ADDR), Some(0xFF));
        // TWAR reset = 0xFE.
        assert_eq!(twi.io_read(0xBA), Some(0xFE));
        // TWCR reset = 0.
        assert_eq!(twi.io_read(TWCR_ADDR), Some(0));
    }

    #[test]
    fn start_produces_0x08() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        do_start(&mut twi, &mut bus);
        assert!(twi.twint(), "TWINT set after START");
        assert_eq!(twi.status(), TW_START);
        // TWSR upper bits expose the status code.
        assert_eq!(twi.io_read(TWSR_ADDR).unwrap() & TWS_MASK, TW_START);
    }

    #[test]
    fn repeated_start_produces_0x10() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x50, vec![0xAB]);
        do_start(&mut twi, &mut bus);
        assert_eq!(twi.status(), TW_START);
        // Address the slave (SLA+W) so the bus is owned, then START again.
        do_transfer(&mut twi, &mut bus, 0x50 << 1, false);
        assert_eq!(twi.status(), TW_MT_SLA_ACK);
        // Repeated START while bus owned.
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTA) | (1 << TWEN));
        run_action(&mut twi, &mut bus);
        assert_eq!(twi.status(), TW_REP_START, "repeated START code");
    }

    #[test]
    fn master_transmit_sla_w_ack() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x42, vec![]);
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x42 << 1, false); // SLA+W (W bit = 0)
        assert_eq!(twi.status(), TW_MT_SLA_ACK);
    }

    #[test]
    fn master_transmit_sla_w_nack_on_empty_bus() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x42 << 1, false);
        assert_eq!(twi.status(), TW_MT_SLA_NACK, "no slave → NACK");
    }

    #[test]
    fn master_transmit_wrong_address_nacks() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x42, vec![]);
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x10 << 1, false); // different addr (W=0)
        assert_eq!(twi.status(), TW_MT_SLA_NACK);
    }

    #[test]
    fn master_transmit_data_ack() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x42, vec![]);
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x42 << 1, false); // SLA+W
        assert_eq!(twi.status(), TW_MT_SLA_ACK);
        do_transfer(&mut twi, &mut bus, 0x37, false); // data
        assert_eq!(twi.status(), TW_MT_DATA_ACK);
        assert_eq!(bus.written, vec![0x37], "slave received the byte");
    }

    #[test]
    fn master_receive_sla_r_then_data() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x42, vec![0xDE, 0xAD]);
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, (0x42 << 1) | 1, false); // SLA+R
        assert_eq!(twi.status(), TW_MR_SLA_ACK);
        // Receive first byte with ACK (more wanted).
        do_receive(&mut twi, &mut bus, true);
        assert_eq!(twi.status(), TW_MR_DATA_ACK);
        assert_eq!(twi.io_read(TWDR_ADDR), Some(0xDE), "first received byte");
        // Receive second (last) byte with NACK.
        do_receive(&mut twi, &mut bus, false);
        assert_eq!(twi.status(), TW_MR_DATA_NACK);
        assert_eq!(twi.io_read(TWDR_ADDR), Some(0xAD), "second received byte");
    }

    #[test]
    fn master_receive_sla_r_nack_on_empty_bus() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, (0x42 << 1) | 1, false); // SLA+R
        assert_eq!(twi.status(), TW_MR_SLA_NACK);
    }

    #[test]
    fn stop_releases_bus_and_clears_twint() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x42, vec![]);
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x42 << 1, false);
        // STOP: TWCR = TWINT | TWSTO | TWEN.
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTO) | (1 << TWEN));
        run_action(&mut twi, &mut bus);
        assert!(!twi.twint(), "TWINT not set after STOP");
        assert!(!twi.is_busy());
        // TWSTO auto-clears.
        assert_eq!(twi.io_read(TWCR_ADDR).unwrap() & (1 << TWSTO), 0);
    }

    #[test]
    fn twint_clears_on_write_and_sets_on_completion() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        // Drive a START; before completion TWINT must be clear.
        twi.set_action_cycles(5);
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTA) | (1 << TWEN));
        assert!(!twi.twint(), "TWINT cleared by write-1");
        assert!(twi.is_busy());
        twi.tick(&mut bus);
        assert!(!twi.twint());
        // Run to completion.
        run_action(&mut twi, &mut bus);
        assert!(twi.twint(), "TWINT set on completion");
    }

    #[test]
    fn status_and_prescaler_are_separable() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        // Set prescaler bits TWPS=0b10 via TWSR write (status bits read-only).
        twi.io_write(TWSR_ADDR, 0b10);
        do_start(&mut twi, &mut bus);
        let twsr = twi.io_read(TWSR_ADDR).unwrap();
        assert_eq!(twsr & TWS_MASK, TW_START, "status code preserved");
        assert_eq!(twsr & TWPS_MASK, 0b10, "prescaler bits preserved");
        // Writing the status bits via TWSR must not change the status code.
        twi.io_write(TWSR_ADDR, 0xFF);
        let twsr2 = twi.io_read(TWSR_ADDR).unwrap();
        assert_eq!(twsr2 & TWS_MASK, TW_START, "status still START (read-only)");
        assert_eq!(twsr2 & TWPS_MASK, 0b11, "prescaler updated");
    }

    #[test]
    fn interrupt_requested_when_twie_and_twint() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        // Enable TWIE alongside the START.
        twi.io_write(
            TWCR_ADDR,
            (1 << TWINT) | (1 << TWSTA) | (1 << TWEN) | (1 << TWIE),
        );
        assert!(!twi.pending_irq(), "no IRQ before completion");
        run_action(&mut twi, &mut bus);
        assert!(twi.twint());
        assert!(twi.pending_irq(), "IRQ requested with TWIE+TWINT");
    }

    #[test]
    fn no_interrupt_without_twie() {
        let mut twi = new_enabled();
        let mut bus = EmptyBus;
        do_start(&mut twi, &mut bus); // TWIE not set
        assert!(twi.twint());
        assert!(!twi.pending_irq(), "no IRQ without TWIE");
    }

    #[test]
    fn write_collision_sets_twwc_while_busy() {
        let mut twi = new_enabled();
        twi.set_action_cycles(5);
        // Start an action; TWDR write while busy must set TWWC and be ignored.
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTA) | (1 << TWEN));
        assert!(twi.is_busy());
        twi.io_write(TWDR_ADDR, 0x99);
        assert_ne!(
            twi.io_read(TWCR_ADDR).unwrap() & (1 << TWWC),
            0,
            "TWWC set on write while busy"
        );
        assert_ne!(twi.io_read(TWDR_ADDR), Some(0x99), "TWDR write ignored");
    }

    #[test]
    fn disable_aborts_and_releases_bus() {
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x42, vec![]);
        do_start(&mut twi, &mut bus);
        assert_eq!(twi.status(), TW_START);
        twi.io_write(TWCR_ADDR, 0);
        assert!(!twi.twint());
        assert!(!twi.is_busy());
        // A tick while disabled does nothing.
        assert!(!twi.tick(&mut bus));
        assert_eq!(twi.status(), TW_NO_INFO);
    }

    #[test]
    fn register_write_then_read_back() {
        // Regression: a register-file slave must store written bytes into `mem`
        // and a subsequent register read (SLA+W → reg-addr → repeated START →
        // SLA+R) must read back from the firmware-selected register pointer,
        // not from mem[0].
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x68, vec![0; 16]);

        // Write phase: START → SLA+W → reg-addr 0x05 → data 0xCC, 0xDD.
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x68 << 1, false); // SLA+W
        assert_eq!(twi.status(), TW_MT_SLA_ACK);
        do_transfer(&mut twi, &mut bus, 0x05, false); // register pointer
        assert_eq!(twi.status(), TW_MT_DATA_ACK);
        do_transfer(&mut twi, &mut bus, 0xCC, false); // mem[5]
        assert_eq!(twi.status(), TW_MT_DATA_ACK);
        do_transfer(&mut twi, &mut bus, 0xDD, false); // mem[6]
        assert_eq!(twi.status(), TW_MT_DATA_ACK);

        // Read phase: select register 0x05 again, then repeated START + SLA+R.
        do_start(&mut twi, &mut bus); // repeated START (bus still owned)
        do_transfer(&mut twi, &mut bus, 0x68 << 1, false); // SLA+W
        assert_eq!(twi.status(), TW_MT_SLA_ACK);
        do_transfer(&mut twi, &mut bus, 0x05, false); // set register pointer
        assert_eq!(twi.status(), TW_MT_DATA_ACK);
        do_start(&mut twi, &mut bus); // repeated START
        assert_eq!(twi.status(), TW_REP_START);
        do_transfer(&mut twi, &mut bus, (0x68 << 1) | 1, false); // SLA+R
        assert_eq!(twi.status(), TW_MR_SLA_ACK);

        // Reading must start at the selected pointer (0x05), not at mem[0].
        do_receive(&mut twi, &mut bus, true);
        assert_eq!(twi.status(), TW_MR_DATA_ACK);
        assert_eq!(twi.io_read(TWDR_ADDR), Some(0xCC), "read back mem[5]");
        do_receive(&mut twi, &mut bus, false);
        assert_eq!(twi.status(), TW_MR_DATA_NACK);
        assert_eq!(twi.io_read(TWDR_ADDR), Some(0xDD), "read back mem[6]");
    }

    #[test]
    fn full_write_transaction_to_memslave() {
        // START → SLA+W → reg-addr 0x05 → data 0xCC → STOP.
        let mut twi = new_enabled();
        let mut bus = MemSlave::new(0x68, vec![0; 16]);
        do_start(&mut twi, &mut bus);
        do_transfer(&mut twi, &mut bus, 0x68 << 1, false);
        assert_eq!(twi.status(), TW_MT_SLA_ACK);
        do_transfer(&mut twi, &mut bus, 0x05, false); // register pointer
        assert_eq!(twi.status(), TW_MT_DATA_ACK);
        do_transfer(&mut twi, &mut bus, 0xCC, false); // data
        assert_eq!(twi.status(), TW_MT_DATA_ACK);
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTO) | (1 << TWEN));
        assert_eq!(bus.written, vec![0x05, 0xCC]);
    }

    // === Property-based tests ===
    use proptest::prelude::*;

    proptest! {
        /// For any 7-bit address, addressing the matching MemSlave with SLA+W
        /// yields ACK, and any other address yields NACK.
        #[test]
        fn prop_address_match_acks(slave in 0u8..=127, probe in 0u8..=127) {
            let mut twi = new_enabled();
            let mut bus = MemSlave::new(slave, vec![]);
            do_start(&mut twi, &mut bus);
            do_transfer(&mut twi, &mut bus, probe << 1, false);
            if probe == slave {
                prop_assert_eq!(twi.status(), TW_MT_SLA_ACK);
            } else {
                prop_assert_eq!(twi.status(), TW_MT_SLA_NACK);
            }
        }

        /// A master read of N bytes from a MemSlave returns exactly the slave's
        /// memory contents in order (ACK on all but the last byte).
        #[test]
        fn prop_master_read_roundtrip(data in proptest::collection::vec(any::<u8>(), 1..8)) {
            let addr = 0x33u8;
            let mut twi = new_enabled();
            let mut bus = MemSlave::new(addr, data.clone());
            do_start(&mut twi, &mut bus);
            do_transfer(&mut twi, &mut bus, (addr << 1) | 1, false); // SLA+R
            prop_assert_eq!(twi.status(), TW_MR_SLA_ACK);
            let mut got = Vec::new();
            let n = data.len();
            for i in 0..n {
                let last = i == n - 1;
                do_receive(&mut twi, &mut bus, !last); // ACK except last
                got.push(twi.io_read(TWDR_ADDR).unwrap());
                let expect = if last { TW_MR_DATA_NACK } else { TW_MR_DATA_ACK };
                prop_assert_eq!(twi.status(), expect);
            }
            prop_assert_eq!(got, data);
        }

        /// The status code (TWS[7:3]) and prescaler bits (TWPS[1:0]) never
        /// overlap: writing arbitrary TWPS leaves the status code intact.
        #[test]
        fn prop_status_prescaler_independent(twps in 0u8..=3) {
            let mut twi = new_enabled();
            let mut bus = EmptyBus;
            twi.io_write(TWSR_ADDR, twps);
            do_start(&mut twi, &mut bus);
            let twsr = twi.io_read(TWSR_ADDR).unwrap();
            prop_assert_eq!(twsr & TWS_MASK, TW_START);
            prop_assert_eq!(twsr & TWPS_MASK, twps);
        }
    }
}

impl mimop::state::RestoreState for AvrTwi {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        self.line.validate_restored()?;
        let bus = &self.line.bus;
        let active = bus.next_event().is_some();
        if self.twps <= 3
            && self.twamr & 1 == 0
            && self.twcr_ctrl & 0x82 == 0
            && self.status & 7 == 0
            && (self.status <= 0xc8 || self.status == TW_NO_INFO)
            && !matches!(bus.phase(), Some(Event::Ack(_) | Event::Address(128.., _)))
            && self.twint == (self.status != TW_NO_INFO)
            && (!self.twint || self.enabled())
            && self.line.action_cycles != Some(0)
            && active == self.is_busy()
            && self.countdown > 0
            && bus.next_event().is_none_or(|d| {
                self.countdown <= d.max(u64::from(self.line.action_cycles.unwrap_or(0)))
            })
            && (bus.held().is_none() || (self.twint && !self.line.hosts.is_empty()))
            && (!self.twint || !active || self.status == 0x38 || bus.phase() == Some(Event::Start))
            && match self.line.slave {
                Slave::Idle => true,
                Slave::Receiver => {
                    self.enabled() && matches!(self.status, 0x60 | 0x68 | 0x80 | TW_NO_INFO)
                }
                Slave::General => {
                    self.enabled() && matches!(self.status, 0x70 | 0x78 | 0x90 | TW_NO_INFO)
                }
                Slave::Transmitter => {
                    self.enabled() && matches!(self.status, 0xa8 | 0xb0 | 0xb8 | TW_NO_INFO)
                }
            }
            && (bus.owner() != Some(Owner::Controller(0))
                || (self.enabled() && self.line.slave == Slave::Idle && (active != self.twint)))
        {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "AvrTwi state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod restore_validation_tests {
    use super::*;
    use mimop::state::RestoreState;

    #[test]
    fn rejects_zero_action_countdown() {
        let mut twi = AvrTwi::new();
        twi.io_write(0xbc, 0xa4);
        twi.countdown = 0;
        assert!(twi.validate_restored().is_err());
    }
}

#[cfg(test)]
mod slave_tests;
