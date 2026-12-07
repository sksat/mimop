//! ATmega328P TWI (2-wire serial interface, I2C-compatible).
//!
//! Register addresses (data memory):
//!   TWBR  = 0xB8 (bit rate generator)
//!   TWSR  = 0xB9 (status: `TWS[7:3]` status code, `TWPS[1:0]` prescaler)
//!   TWAR  = 0xBA (slave address: `TWA[6:0]`, TWGCE bit 0)
//!   TWDR  = 0xBB (data / address shift register)
//!   TWCR  = 0xBC (control: TWINT, TWEA, TWSTA, TWSTO, TWWC, TWEN, -, TWIE)
//!   TWAMR = 0xBD (slave address mask: `TWAM[6:1]`)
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
//! Slave operation is not modeled; this peripheral implements master
//! transmitter and master receiver modes.
//!
//! Bus partner model:
//!   The device(s) on the bus are represented by an injected [`TwiBusModel`].
//!   Tests provide a model that decides whether an addressed slave responds
//!   (ACK) and what data it returns on master reads. This keeps the emulator
//!   deterministic and lets tests drive the full transaction.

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

/// Default number of system clocks an action (START/byte transfer) takes to
/// complete before TWINT is set again. The exact figure depends on TWBR/TWPS;
/// for determinism this peripheral uses a fixed, configurable delay rather
/// than a cycle-accurate SCL model. A value of 9 approximates one address/data
/// byte plus its ACK bit at the SCL period scale used in tests.
const DEFAULT_ACTION_CYCLES: u32 = 9;

/// Result of a bus partner responding to a master action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TwiResponse {
    /// Slave acknowledged.
    Ack,
    /// Slave did not acknowledge.
    Nack,
}

/// Model of the device(s) on the TWI bus, injected for deterministic testing.
///
/// The default implementation models an empty bus (every address NACKs and
/// reads return 0xFF, mirroring an idle pulled-up SDA line).
pub trait TwiBusModel {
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
/// Behaves like a typical I2C register-file device (e.g. an EEPROM or sensor):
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

impl TwiBusModel for MemSlave {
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
        // selected by a preceding write, matching real register-file devices.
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

/// A bus model that NACKs every address (no devices present).
#[derive(Debug, Default, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct EmptyBus;

impl TwiBusModel for EmptyBus {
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

/// What action the master is currently executing (after TWINT was cleared).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum PendingAction {
    None,
    Start,
    /// Transmitting the byte currently in TWDR (address or data).
    Transmit,
    /// Receiving a byte into TWDR.
    Receive,
}

/// ATmega328P TWI master peripheral.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AvrTwi {
    /// TWBR: bit rate generator.
    twbr: u8,
    /// TWSR: status code (TWS[7:3]) combined with prescaler bits (TWPS[1:0]).
    twps: u8,
    status: u8,
    /// TWAR: slave address + TWGCE.
    twar: u8,
    /// TWDR: data / address.
    twdr: u8,
    /// TWAMR: address mask.
    twamr: u8,
    /// TWCR control bits, *excluding* TWINT which is tracked separately.
    /// Holds TWEA, TWSTA, TWSTO, TWEN, TWIE, TWWC.
    twcr_ctrl: u8,
    /// TWINT flag (set = action complete / firmware attention required).
    twint: bool,
    /// Whether the master currently owns the bus (issued START, no STOP yet).
    bus_owned: bool,
    /// Current in-flight action and its remaining countdown.
    action: PendingAction,
    countdown: u32,
    /// Number of cycles each action takes (deterministic, configurable).
    action_cycles: u32,
    /// True when the byte being transmitted is an address (SLA+W / SLA+R)
    /// loaded into TWDR right after a START, rather than a data byte.
    addressing: bool,
    /// True when the next non-START/STOP action is a master-receiver data read
    /// (set when SLA+R is acknowledged; cleared on START / SLA+W).
    expect_receive: bool,
}

impl Default for AvrTwi {
    fn default() -> Self {
        Self::new()
    }
}

impl AvrTwi {
    pub(crate) fn valid_saved_state(&self) -> bool {
        self.action_cycles > 0 && (self.action == PendingAction::None || self.countdown > 0)
    }

    pub fn reset(&mut self) {
        *self = Self {
            action_cycles: self.action_cycles,
            ..Self::new()
        };
    }
    /// An active action sets TWINT on its completion cycle.
    pub fn next_event_in(&self) -> u64 {
        if self.tick_idle() {
            u64::MAX
        } else {
            u64::from(self.countdown.max(1))
        }
    }
    /// True when clocking cannot change this peripheral.
    pub fn tick_idle(&self) -> bool {
        self.action == PendingAction::None
    }

    /// Advance exactly `n` clocks, OR-ing completion events.
    pub fn advance(&mut self, n: u64, model: &mut dyn TwiBusModel) -> bool {
        if self.tick_idle() {
            return false;
        }
        let mut event = false;
        for _ in 0..n {
            event |= self.tick(model);
        }
        event
    }

    pub fn new() -> Self {
        Self {
            twbr: 0,
            twps: 0,
            // Reset status is TW_NO_INFO (0xF8).
            status: TW_NO_INFO,
            twar: 0xFE, // reset value: TWA=0x7F, TWGCE=0
            twdr: 0xFF, // reset value
            twamr: 0,
            twcr_ctrl: 0,
            twint: false,
            bus_owned: false,
            action: PendingAction::None,
            countdown: 0,
            action_cycles: DEFAULT_ACTION_CYCLES,
            addressing: false,
            expect_receive: false,
        }
    }

    /// Override the per-action cycle count (for deterministic test timing).
    pub fn set_action_cycles(&mut self, cycles: u32) {
        self.action_cycles = cycles.max(1);
    }

    /// Whether TWEN (the TWI peripheral) is enabled.
    fn enabled(&self) -> bool {
        self.twcr_ctrl & (1 << TWEN) != 0
    }

    /// Whether an action is currently in flight (TWINT not yet re-set).
    pub fn is_busy(&self) -> bool {
        self.action != PendingAction::None
    }

    /// Current status code (`TWS[7:3]`).
    pub fn status(&self) -> u8 {
        self.status
    }

    /// Current TWINT state.
    pub fn twint(&self) -> bool {
        self.twint
    }

    /// Whether a TWI interrupt is requested: TWEN && TWIE && TWINT.
    pub fn pending_irq(&self) -> bool {
        self.enabled() && self.twcr_ctrl & (1 << TWIE) != 0 && self.twint
    }

    /// Reconstruct the TWCR register value for reads.
    fn twcr_value(&self) -> u8 {
        let mut v = self.twcr_ctrl;
        if self.twint {
            v |= 1 << TWINT;
        } else {
            v &= !(1 << TWINT);
        }
        // TWSTO self-clears once a STOP completes; we clear it on completion.
        v
    }

    /// Reconstruct the TWSR register value (status | prescaler).
    fn twsr_value(&self) -> u8 {
        (self.status & TWS_MASK) | (self.twps & TWPS_MASK)
    }

    /// Begin an action in response to a TWINT-clearing TWCR write.
    /// Decodes the requested action from the control bits.
    fn dispatch_action(&mut self) {
        // STOP takes priority and is handled synchronously (no TWINT afterwards).
        if self.twcr_ctrl & (1 << TWSTO) != 0 {
            self.bus_owned = false;
            self.status = TW_NO_INFO;
            self.action = PendingAction::None;
            self.twint = false;
            // TWSTO auto-clears once the STOP has been sent.
            self.twcr_ctrl &= !(1 << TWSTO);
            return;
        }

        if self.twcr_ctrl & (1 << TWSTA) != 0 {
            // START (or repeated START if the bus is already owned).
            self.action = PendingAction::Start;
            self.countdown = self.action_cycles;
            return;
        }

        // No START / STOP: transmit or receive depending on bus phase.
        // The decision (transmit vs receive) is captured at completion time
        // based on the last addressing phase, tracked via `expect_receive`.
        if self.expect_receive {
            self.action = PendingAction::Receive;
        } else {
            self.action = PendingAction::Transmit;
        }
        self.countdown = self.action_cycles;
    }

    /// Advance one system clock. Drives any in-flight action toward completion
    /// and provides the bus partner its turn to respond.
    ///
    /// `model` is the bus device model that decides ACK/NACK and read data.
    /// Returns true if an action completed on this tick (TWINT newly set).
    pub fn tick(&mut self, model: &mut dyn TwiBusModel) -> bool {
        if !self.enabled() || self.action == PendingAction::None {
            return false;
        }
        self.countdown -= 1;
        if self.countdown > 0 {
            return false;
        }

        match self.action {
            PendingAction::Start => {
                self.status = if self.bus_owned {
                    TW_REP_START
                } else {
                    TW_START
                };
                self.bus_owned = true;
                self.expect_receive = false;
            }
            PendingAction::Transmit => {
                // TWDR holds either SLA+W/SLA+R (addressing) or a data byte.
                // Addressing is distinguished by `addressing` being set when the
                // firmware loaded an address right after a START.
                if self.addressing {
                    let addr = self.twdr >> 1;
                    let read = self.twdr & 1 != 0;
                    if read {
                        match model.on_address_read(addr) {
                            TwiResponse::Ack => {
                                self.status = TW_MR_SLA_ACK;
                                self.expect_receive = true;
                            }
                            TwiResponse::Nack => {
                                self.status = TW_MR_SLA_NACK;
                                self.expect_receive = false;
                            }
                        }
                    } else {
                        match model.on_address_write(addr) {
                            TwiResponse::Ack => self.status = TW_MT_SLA_ACK,
                            TwiResponse::Nack => self.status = TW_MT_SLA_NACK,
                        }
                        self.expect_receive = false;
                    }
                    self.addressing = false;
                } else {
                    // Data byte in master-transmitter mode.
                    match model.on_data_write(self.twdr) {
                        TwiResponse::Ack => self.status = TW_MT_DATA_ACK,
                        TwiResponse::Nack => self.status = TW_MT_DATA_NACK,
                    }
                }
            }
            PendingAction::Receive => {
                let master_ack = self.twcr_ctrl & (1 << TWEA) != 0;
                let byte = model.on_data_read(master_ack);
                self.twdr = byte;
                self.status = if master_ack {
                    TW_MR_DATA_ACK
                } else {
                    TW_MR_DATA_NACK
                };
            }
            PendingAction::None => unreachable!(),
        }

        self.action = PendingAction::None;
        self.twint = true;
        true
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
                // TWDR: writable only while TWINT is set (bus not busy).
                // A write while busy sets TWWC and is ignored.
                if self.is_busy() {
                    self.twcr_ctrl |= 1 << TWWC;
                } else {
                    self.twdr = value;
                    self.twcr_ctrl &= !(1 << TWWC);
                    // Loading TWDR after a START arms an addressing transmit.
                    if self.bus_owned
                        && matches!(self.status, TW_START | TW_REP_START)
                        && self.twint
                    {
                        self.addressing = true;
                    }
                }
                true
            }
            0xBC => {
                self.write_twcr(value);
                true
            }
            0xBD => {
                self.twamr = value;
                true
            }
            _ => false,
        }
    }

    /// Apply a write to TWCR, handling TWINT write-1-to-clear and action dispatch.
    fn write_twcr(&mut self, value: u8) {
        // Capture control bits (TWINT excluded; it is status-like here).
        // TWWC is read-only from firmware's perspective; preserve our own.
        let preserved_twwc = self.twcr_ctrl & (1 << TWWC);
        self.twcr_ctrl = (value & !(1 << TWINT) & !(1 << TWWC)) | preserved_twwc;

        if value & (1 << TWEN) == 0 {
            // Disabling TWI aborts everything and releases the bus.
            self.twint = false;
            self.action = PendingAction::None;
            self.bus_owned = false;
            self.addressing = false;
            self.expect_receive = false;
            self.status = TW_NO_INFO;
            return;
        }

        // Writing 1 to TWINT clears it and triggers the next action.
        if value & (1 << TWINT) != 0
            && (self.twint || self.bus_owned || self.action == PendingAction::None)
        {
            self.twint = false;
            self.dispatch_action();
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
    fn run_action(twi: &mut AvrTwi, model: &mut dyn TwiBusModel) {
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
    fn do_start(twi: &mut AvrTwi, model: &mut dyn TwiBusModel) {
        // TWCR = TWINT | TWSTA | TWEN.
        twi.io_write(TWCR_ADDR, (1 << TWINT) | (1 << TWSTA) | (1 << TWEN));
        run_action(twi, model);
    }

    /// Load TWDR with `byte` and clock it out (TWCR = TWINT | TWEN [+ TWEA]).
    fn do_transfer(twi: &mut AvrTwi, model: &mut dyn TwiBusModel, byte: u8, twea: bool) {
        twi.io_write(TWDR_ADDR, byte);
        let mut ctrl = (1 << TWINT) | (1 << TWEN);
        if twea {
            ctrl |= 1 << TWEA;
        }
        twi.io_write(TWCR_ADDR, ctrl);
        run_action(twi, model);
    }

    /// Clock in a received byte in master-receiver mode (no TWDR load).
    fn do_receive(twi: &mut AvrTwi, model: &mut dyn TwiBusModel, twea: bool) {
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
        // STOP completes synchronously; TWINT is NOT set after a STOP.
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

impl essiun_core::state::RestoreState for AvrTwi {
    fn validate_restored(&self) -> Result<(), essiun_core::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(essiun_core::state::StateError::InvalidState(
                "AvrTwi state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod restore_validation_tests {
    use super::*;
    use essiun_core::state::RestoreState;

    #[test]
    fn rejects_zero_action_countdown() {
        let mut twi = AvrTwi::new();
        twi.action = PendingAction::Start;
        twi.countdown = 0;
        assert!(twi.validate_restored().is_err());
    }
}
