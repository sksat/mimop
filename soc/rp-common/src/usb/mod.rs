//! RP device controller, RP2040 §4.1.2 and RP2350 §12.7.3.
//! Register offsets are bytes. The bus owner supplies cable, clock and VBUS pin independently.
//! Link changes are immediate. Disconnect cancels the exchange and enters
//! suspend. Bus reset preserves DPRAM and latched completions, clears the
//! address, stall arms and selectors, and cancels the exchange. Only a
//! peripheral reset clears the register bank. SOF timestamps use absolute
//! bus time, four PHY ticks per bit, modulo the 21-bit counter.
use crate::write_kind::WriteKind;
use mimop::{
    state::{RestoreState, StateError},
    usb::*,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusError {
    Crc,
    BitStuff,
    Timeout,
    Sequence,
}
pub mod boot;
mod host;
mod pair;
pub mod uf2;
pub use pair::{Companion, Pair, Participant};
mod phy;
mod transfer;
use transfer::Pending;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Variant {
    Rp2040,
    Rp2350,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsupportedHostMode;

mod registers;
use registers::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Silicon {
    Rp2040,
    Rp2350,
    Hung {
        e2: bool,
        e5: bool,
    },
    Early {
        e2: bool,
        e5: bool,
        wedged: bool,
        idle_until: Option<u64>,
    },
}

/// The clk_sys frequency from which no status signal of the controller is lost (RP2040-E16 and
/// RP2350-E12).
pub const SAFE_CLK_SYS: u64 = 52_800_000;

/// Bits of idle bus that end the reset with RP2040-E5: 800 µs.
const RESET_IDLE: u64 = 9600;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Controller {
    variant: Silicon,
    #[serde(with = "mimop::state::array")]
    ram: [u8; 4096],
    #[serde(with = "mimop::state::array")]
    registers: [u32; 70],
    cable: bool,
    clock: bool,
    vbus: bool,
    overcurrent: bool,
    edges: u32,
    select: u32,
    queued: u32,
    pending: Option<Pending>,
    idle: Option<u64>,
    remote_wake: bool,
    deadline: Option<u64>,
}
impl Controller {
    pub fn new(variant: Variant) -> Self {
        let mut registers = [0; 70];
        registers[USBPHY_TRIM] = USBPHY_TRIM_DM_PULLDN_TRIM | USBPHY_TRIM_DP_PULLDN_TRIM;
        registers[NAK_POLL] = 0x100010;
        if variant == Variant::Rp2350 {
            registers[MAIN_CTRL] = MAIN_CTRL_PHY_ISO;
            registers[SIE_CTRL] = SIE_CTRL_PULLDOWN_EN;
            registers[USB_MUXING] = USB_MUXING_TO_PHY;
            registers[LINESTATE_TUNING] = 248;
        }
        Self {
            variant: if variant == Variant::Rp2350 {
                Silicon::Rp2350
            } else {
                Silicon::Rp2040
            },
            ram: [0; 4096],
            registers,
            cable: false,
            clock: false,
            vbus: false,
            overcurrent: false,
            edges: 0,
            select: 0,
            queued: 0,
            pending: None,
            idle: None,
            remote_wake: false,
            deadline: None,
        }
    }
    fn configure_rp2040(&mut self, e2: bool, e5: bool) {
        if e2 || e5 {
            self.variant = Silicon::Early {
                e2,
                e5,
                wedged: false,
                idle_until: None,
            };
        }
    }
    pub fn variant(&self) -> Variant {
        if self.is_rp2350() {
            Variant::Rp2350
        } else {
            Variant::Rp2040
        }
    }
    fn is_rp2350(&self) -> bool {
        self.variant == Silicon::Rp2350
    }
    pub fn reset(&mut self) {
        let mut fresh = Self::new(self.variant());
        if let Silicon::Early { e2, e5, .. } | Silicon::Hung { e2, e5 } = self.variant {
            fresh.configure_rp2040(e2, e5);
        }
        fresh.ram = self.ram;
        fresh.overcurrent = self.overcurrent;
        fresh.set_link(self.cable, self.clock, self.vbus);
        *self = fresh;
    }
    pub fn dpram(&self) -> &[u8; 4096] {
        &self.ram
    }
    pub fn dpram_mut(&mut self) -> &mut [u8; 4096] {
        &mut self.ram
    }
    pub fn set_link(&mut self, cable: bool, clock: bool, vbus: bool) {
        self.cable = cable;
        self.clock = clock;
        self.vbus = vbus;
        self.refresh();
    }
    fn update_status(&mut self, mask: u32, high: bool, irq: u32) {
        if (self.registers[SIE_STATUS] & mask != 0) != high {
            self.registers[SIE_STATUS] ^= mask;
            self.edges |= irq;
        }
    }
    fn refresh(&mut self) {
        let p = self.registers[USB_PWR];
        let link = self.pull_up();
        self.update_status(
            SIE_STATUS_VBUS_DETECTED,
            if p & USB_PWR_VBUS_DETECT_OVERRIDE_EN != 0 {
                p & USB_PWR_VBUS_DETECT != 0
            } else {
                self.vbus
            },
            0,
        );
        if !link && self.registers[SIE_STATUS] & SIE_STATUS_CONNECTED != 0 {
            self.cancel();
            self.idle = None;
            self.remote_wake = false;
            self.update_status(SIE_STATUS_SUSPENDED, true, INTR_DEV_SUSPEND);
        }
        if !link {
            self.set_reset_until(None);
        }
        let connected = link && self.reset_until().is_none();
        self.update_status(SIE_STATUS_CONNECTED, connected, INTR_DEV_CONN_DIS);
    }
    /// When the device leaves the RESET state if the bus is idle until then (RP2040 B.5.4).
    fn reset_until(&self) -> Option<u64> {
        match self.variant {
            Silicon::Early { idle_until, .. } => idle_until,
            _ => None,
        }
    }
    fn set_reset_until(&mut self, time: Option<u64>) {
        if let Silicon::Early { idle_until, .. } = &mut self.variant {
            *idle_until = time;
        }
    }
    fn end_reset(&mut self, at: u64) {
        if self.reset_until().is_some_and(|t| at >= t) {
            let idle = self.line_state(at) == LINE_STATE_J;
            self.set_reset_until((!idle).then(|| at.saturating_add(RESET_IDLE)));
            self.refresh();
        }
    }
    fn cancel(&mut self) {
        self.pending = None;
        self.deadline = None;
    }
    /// The model has one non-idle state, from token to handshake. Sample
    /// the watchdog on entry, rounding 48 MHz cycles up to a bus bit (minimum one).
    /// Expiry precedes a simultaneous handshake.
    pub fn next_due(&self) -> Option<u64> {
        let times = [self.deadline, self.idle, self.reset_until()];
        times.into_iter().flatten().min()
    }
    pub fn advance(&mut self, at: u64) {
        self.end_reset(at);
        if self.idle.is_some_and(|t| at >= t) {
            self.suspend(at)
        }
        if self.deadline.is_some_and(|limit| at >= limit) {
            self.deadline = None;
            self.registers[DEV_SM_WATCHDOG] |= DEV_SM_WATCHDOG_FIRED;
            if self.registers[DEV_SM_WATCHDOG] & DEV_SM_WATCHDOG_RESET != 0 {
                self.cancel();
            }
        }
    }
    fn raw(&self) -> u32 {
        let mut bits = self.edges
            | if self.registers[DEV_SM_WATCHDOG] & DEV_SM_WATCHDOG_FIRED != 0 {
                INTR_DEV_SM_WATCHDOG_FIRED
            } else {
                0
            };
        for (src, dst) in [
            (SIE_STATUS_TRANS_COMPLETE, INTR_TRANS_COMPLETE),
            (SIE_STATUS_DATA_SEQ_ERROR, INTR_ERROR_DATA_SEQ),
            (SIE_STATUS_RX_TIMEOUT, INTR_ERROR_RX_TIMEOUT),
            (SIE_STATUS_RX_OVERFLOW, INTR_ERROR_RX_OVERFLOW),
            (SIE_STATUS_BIT_STUFF_ERROR, INTR_ERROR_BIT_STUFF),
            (SIE_STATUS_CRC_ERROR, INTR_ERROR_CRC),
            (SIE_STATUS_STALL_REC, INTR_STALL),
            (SIE_STATUS_VBUS_DETECTED, INTR_VBUS_DETECT),
            (SIE_STATUS_BUS_RESET, INTR_BUS_RESET),
            (SIE_STATUS_RESUME, INTR_DEV_RESUME_FROM_HOST),
            (SIE_STATUS_SETUP_REC, INTR_SETUP_REQ),
            (SIE_STATUS_RX_SHORT_PACKET, INTR_RX_SHORT_PACKET),
            (SIE_STATUS_ENDPOINT_ERROR, INTR_ENDPOINT_ERROR),
        ] {
            bits |= if self.registers[SIE_STATUS] & src != 0 {
                dst
            } else {
                0
            };
        }
        for (reg, dst) in [
            (BUFF_STATUS, INTR_BUFF_STATUS),
            (EP_ABORT_DONE, INTR_ABORT_DONE),
            (EP_STATUS_STALL_NAK, INTR_EP_STALL_NAK),
        ] {
            bits |= if self.registers[reg] != 0 { dst } else { 0 };
        }
        if self.registers[NAK_POLL] & STOPPED != 0 {
            bits |= INTR_EPX_STOPPED_ON_NAK;
        }
        if self.registers[MAIN_CTRL] & MAIN_CTRL_HOST_NDEVICE != 0
            && bits & INTR_DEV_RESUME_FROM_HOST != 0
        {
            bits = bits & !INTR_DEV_RESUME_FROM_HOST | INTR_HOST_RESUME;
        }
        bits
    }
    fn ints(&self) -> u32 {
        self.raw() & self.registers[INTE] | self.registers[INTF]
    }
    pub fn irq(&self) -> bool {
        self.ints() != 0
    }
    pub fn read(&mut self, offset: usize, at: u64) -> u32 {
        self.advance(at);
        if !offset.is_multiple_of(4) {
            return 0;
        }
        match offset / 4 {
            USBPHY_DIRECT => self.registers[USBPHY_DIRECT] | self.rx() << 16,
            SIE_STATUS => {
                let p = self.registers[USB_PWR];
                let oc = if p & USB_PWR_OVERCURR_DETECT_EN != 0 {
                    p & USB_PWR_OVERCURR_DETECT != 0
                } else {
                    self.overcurrent
                };
                self.registers[SIE_STATUS] | self.line_state(at) | u32::from(oc) << 10
            }
            SM_STATE if self.is_rp2350() => u32::from(self.pending.is_some()),
            SOF_RD => {
                self.edges &= !(INTR_DEV_SOF | INTR_HOST_SOF);
                self.registers[SOF_RD]
            }
            INTR => self.raw(),
            INTS => self.ints(),
            SOF_TIMESTAMP_RAW if self.is_rp2350() => timestamp(at),
            _ => self.registers.get(offset / 4).copied().unwrap_or(0),
        }
    }
    fn mask(&self, offset: usize) -> u32 {
        match offset / 4 {
            ADDR_ENDP => ADDR_ENDP_ENDPOINT | ADDR_ENDP_ADDRESS,
            ADDR_ENDP1..=ADDR_ENDP15 => {
                ADDR_ENDP1_INTEP_PREAMBLE
                    | ADDR_ENDP1_INTEP_DIR
                    | ADDR_ENDP1_ENDPOINT
                    | ADDR_ENDP1_ADDRESS
            }
            MAIN_CTRL => {
                MAIN_CTRL_SIM_TIMING
                    | MAIN_CTRL_HOST_NDEVICE
                    | MAIN_CTRL_CONTROLLER_EN
                    | if self.is_rp2350() {
                        MAIN_CTRL_PHY_ISO
                    } else {
                        0
                    }
            }
            SIE_CTRL => {
                SIE_CTRL_EP0_INT_STALL
                    | SIE_CTRL_EP0_DOUBLE_BUF
                    | SIE_CTRL_EP0_INT_1BUF
                    | SIE_CTRL_EP0_INT_2BUF
                    | SIE_CTRL_EP0_INT_NAK
                    | SIE_CTRL_DIRECT_EN
                    | SIE_CTRL_DIRECT_DP
                    | SIE_CTRL_DIRECT_DM
                    | SIE_CTRL_TRANSCEIVER_PD
                    | SIE_CTRL_RPU_OPT
                    | SIE_CTRL_PULLUP_EN
                    | SIE_CTRL_PULLDOWN_EN
                    | SIE_CTRL_VBUS_EN
                    | SIE_CTRL_KEEP_ALIVE_EN
                    | SIE_CTRL_SOF_EN
                    | SIE_CTRL_SOF_SYNC
                    | SIE_CTRL_PREAMBLE_EN
                    | SIE_CTRL_RECEIVE_DATA
                    | SIE_CTRL_SEND_DATA
                    | SIE_CTRL_SEND_SETUP
                    | if self.is_rp2350() {
                        SIE_CTRL_EP0_STOP_ON_SHORT_PACKET
                    } else {
                        0
                    }
            }
            INT_EP_CTRL => INT_EP_CTRL_INT_EP_ACTIVE,
            EP_ABORT => u32::MAX,
            EP_STALL_ARM => EP_STALL_ARM_EP0_IN | EP_STALL_ARM_EP0_OUT,
            NAK_POLL => {
                NAK_POLL_DELAY_FS
                    | NAK_POLL_DELAY_LS
                    | if self.is_rp2350() {
                        NAK_POLL_STOP_EPX_ON_NAK
                    } else {
                        0
                    }
            }
            USB_MUXING => {
                USB_MUXING_SOFTCON
                    | USB_MUXING_TO_DIGITAL_PAD
                    | USB_MUXING_TO_EXTPHY
                    | USB_MUXING_TO_PHY
                    | if self.is_rp2350() {
                        USB_MUXING_SWAP_DPDM | USB_MUXING_USBPHY_AS_GPIO
                    } else {
                        0
                    }
            }
            USB_PWR => {
                USB_PWR_OVERCURR_DETECT_EN
                    | USB_PWR_OVERCURR_DETECT
                    | USB_PWR_VBUS_DETECT_OVERRIDE_EN
                    | USB_PWR_VBUS_DETECT
                    | USB_PWR_VBUS_EN_OVERRIDE_EN
                    | USB_PWR_VBUS_EN
            }
            USBPHY_DIRECT => {
                USBPHY_DIRECT_TX_DIFFMODE
                    | USBPHY_DIRECT_TX_FSSLEW
                    | USBPHY_DIRECT_TX_PD
                    | USBPHY_DIRECT_RX_PD
                    | USBPHY_DIRECT_TX_DM
                    | USBPHY_DIRECT_TX_DP
                    | USBPHY_DIRECT_TX_DM_OE
                    | USBPHY_DIRECT_TX_DP_OE
                    | USBPHY_DIRECT_DM_PULLDN_EN
                    | USBPHY_DIRECT_DM_PULLUP_EN
                    | USBPHY_DIRECT_DM_PULLUP_HISEL
                    | USBPHY_DIRECT_DP_PULLDN_EN
                    | USBPHY_DIRECT_DP_PULLUP_EN
                    | USBPHY_DIRECT_DP_PULLUP_HISEL
                    | if self.is_rp2350() {
                        USBPHY_DIRECT_RX_DM_OVERRIDE
                            | USBPHY_DIRECT_RX_DP_OVERRIDE
                            | USBPHY_DIRECT_RX_DD_OVERRIDE
                    } else {
                        0
                    }
            }
            USBPHY_DIRECT_OVERRIDE => {
                USBPHY_DIRECT_OVERRIDE_TX_DIFFMODE_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DM_PULLUP_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_FSSLEW_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_PD_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_RX_PD_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_DM_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_DP_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_DM_OE_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_TX_DP_OE_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DM_PULLDN_EN_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DP_PULLDN_EN_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DP_PULLUP_EN_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DM_PULLUP_HISEL_OVERRIDE_EN
                    | USBPHY_DIRECT_OVERRIDE_DP_PULLUP_HISEL_OVERRIDE_EN
                    | if self.is_rp2350() {
                        USBPHY_DIRECT_OVERRIDE_RX_DM_OVERRIDE_EN
                            | USBPHY_DIRECT_OVERRIDE_RX_DP_OVERRIDE_EN
                            | USBPHY_DIRECT_OVERRIDE_RX_DD_OVERRIDE_EN
                    } else {
                        0
                    }
            }
            USBPHY_TRIM => USBPHY_TRIM_DM_PULLDN_TRIM | USBPHY_TRIM_DP_PULLDN_TRIM,
            LINESTATE_TUNING if self.is_rp2350() => {
                LINESTATE_TUNING_SPARE_FIX
                    | LINESTATE_TUNING_DEV_LS_WAKE_FIX
                    | LINESTATE_TUNING_DEV_RX_ERR_QUIESCE
                    | LINESTATE_TUNING_SIE_RX_CHATTER_SE0_FIX
                    | LINESTATE_TUNING_SIE_RX_BITSTUFF_FIX
                    | LINESTATE_TUNING_DEV_BUFF_CONTROL_DOUBLE_READ_FIX
                    | LINESTATE_TUNING_MULTI_HUB_FIX
                    | LINESTATE_TUNING_LINESTATE_DELAY
                    | LINESTATE_TUNING_RCV_DELAY
            }
            INTE | INTF => {
                INTR_EP_STALL_NAK
                    | INTR_ABORT_DONE
                    | INTR_DEV_SOF
                    | INTR_SETUP_REQ
                    | INTR_DEV_RESUME_FROM_HOST
                    | INTR_DEV_SUSPEND
                    | INTR_DEV_CONN_DIS
                    | INTR_BUS_RESET
                    | INTR_VBUS_DETECT
                    | INTR_STALL
                    | INTR_ERROR_CRC
                    | INTR_ERROR_BIT_STUFF
                    | INTR_ERROR_RX_OVERFLOW
                    | INTR_ERROR_RX_TIMEOUT
                    | INTR_ERROR_DATA_SEQ
                    | INTR_BUFF_STATUS
                    | INTR_TRANS_COMPLETE
                    | INTR_HOST_SOF
                    | INTR_HOST_RESUME
                    | INTR_HOST_CONN_DIS
                    | if self.is_rp2350() {
                        INTR_EPX_STOPPED_ON_NAK
                            | INTR_DEV_SM_WATCHDOG_FIRED
                            | INTR_ENDPOINT_ERROR
                            | INTR_RX_SHORT_PACKET
                    } else {
                        0
                    }
            }
            DEV_SM_WATCHDOG if self.is_rp2350() => {
                DEV_SM_WATCHDOG_ENABLE | DEV_SM_WATCHDOG_LIMIT | DEV_SM_WATCHDOG_RESET
            }
            _ => 0,
        }
    }
    pub fn write(
        &mut self,
        offset: usize,
        value: u32,
        kind: WriteKind,
    ) -> Result<(), UnsupportedHostMode> {
        if !offset.is_multiple_of(4) || offset / 4 > DEV_SM_WATCHDOG {
            return Ok(());
        }
        let i = offset / 4;
        let old = self.registers[i];
        let x = kind.apply(old, value) & self.mask(offset);
        match offset / 4 {
            SOF_WR => {
                self.registers[SOF_RD] = kind.apply(self.registers[SOF_RD], value) & FRAME_NUMBER
            }
            NAK_POLL if self.is_rp2350() => self.registers[i] = x | (old & STOPPED & !value),

            SIE_STATUS => {
                self.registers[SIE_STATUS] &= !(value
                    & (SIE_STATUS_DATA_SEQ_ERROR
                        | SIE_STATUS_ACK_REC
                        | SIE_STATUS_STALL_REC
                        | SIE_STATUS_NAK_REC
                        | SIE_STATUS_RX_TIMEOUT
                        | SIE_STATUS_RX_OVERFLOW
                        | SIE_STATUS_BIT_STUFF_ERROR
                        | SIE_STATUS_CRC_ERROR
                        | SIE_STATUS_ENDPOINT_ERROR
                        | SIE_STATUS_BUS_RESET
                        | SIE_STATUS_TRANS_COMPLETE
                        | SIE_STATUS_SETUP_REC
                        | SIE_STATUS_RX_SHORT_PACKET
                        | SIE_STATUS_RESUME));
                if value & SPEED != 0 {
                    self.edges &= !INTR_HOST_CONN_DIS;
                }
                if value & SIE_STATUS_CONNECTED != 0 {
                    self.edges &= !(INTR_DEV_CONN_DIS)
                }
                if value & SIE_STATUS_SUSPENDED != 0 {
                    self.edges &= !(INTR_DEV_SUSPEND)
                }
            }
            BUFF_STATUS => {
                let next = self.queued & value;
                self.registers[BUFF_STATUS] = (old & !value) | next;
                self.registers[BUFF_CPU_SHOULD_HANDLE] =
                    (self.registers[BUFF_CPU_SHOULD_HANDLE] ^ next) & self.registers[BUFF_STATUS];
                self.queued &= !value;
            }
            EP_ABORT | EP_STALL_ARM if self.hosting() => {}
            EP_ABORT => {
                // Abort wins over a pending handshake. Ownership is safe at this write.
                if self.pending.is_some_and(|p| p.aborted(x)) {
                    self.cancel();
                }
                self.registers[i] = x;
                self.registers[EP_ABORT_DONE] |= x & !old;
            }
            DEV_SM_WATCHDOG if self.is_rp2350() => {
                self.registers[i] = x | (old & DEV_SM_WATCHDOG_FIRED & !value);
                if x & DEV_SM_WATCHDOG_ENABLE == 0 {
                    self.deadline = None;
                }
            }
            EP_ABORT_DONE | EP_STATUS_STALL_NAK | EP_RX_ERROR => self.registers[i] &= !value,
            EP_TX_ERROR => {
                self.registers[i] &= !((value | value >> 1) & 0x55555555).wrapping_mul(3)
            }
            _ if self.mask(offset) != 0 => {
                let watch_lines = matches!(i, USBPHY_DIRECT | USBPHY_DIRECT_OVERRIDE)
                    && self.registers[LINESTATE_TUNING] & LINESTATE_TUNING_DEV_LS_WAKE_FIX != 0
                    && self.registers[SIE_STATUS] & SIE_STATUS_SUSPENDED != 0;
                let previous = watch_lines.then(|| self.rx() & 6);
                self.registers[i] = x;
                if let Some(old) = previous {
                    let new = self.rx() & 6;
                    if old != new && matches!(new, 0 | 4) {
                        self.update_status(SIE_STATUS_SUSPENDED, false, INTR_DEV_SUSPEND);
                    }
                }
                if i == SIE_CTRL
                    && value & SIE_CTRL_RESUME != 0
                    && kind != WriteKind::Clr
                    && self.registers[SIE_STATUS] & SIE_STATUS_SUSPENDED != 0
                    && self.pull_up()
                {
                    self.remote_wake = true;
                    self.update_status(SIE_STATUS_SUSPENDED, false, INTR_DEV_SUSPEND);
                }
                self.refresh();
            }
            _ => {}
        }
        Ok(())
    }
}
fn timestamp(at: u64) -> u32 {
    ((at as u32) << 2) & TIMESTAMP_MASK
}

impl RestoreState for Controller {
    fn validate_restored(&self) -> Result<(), StateError> {
        let mut check = self.clone();
        check.refresh();
        let valid = self.registers.iter().enumerate().all(|(i, &x)| {
            x & !match i {
                SOF_RD => FRAME_NUMBER,
                NAK_POLL if self.is_rp2350() => self.mask(i * 4) | STOPPED,
                SIE_STATUS => {
                    SPEED
                        | SIE_STATUS_DATA_SEQ_ERROR
                        | SIE_STATUS_ACK_REC
                        | SIE_STATUS_STALL_REC
                        | SIE_STATUS_NAK_REC
                        | SIE_STATUS_RX_TIMEOUT
                        | SIE_STATUS_RX_OVERFLOW
                        | SIE_STATUS_BIT_STUFF_ERROR
                        | SIE_STATUS_CRC_ERROR
                        | SIE_STATUS_BUS_RESET
                        | SIE_STATUS_TRANS_COMPLETE
                        | SIE_STATUS_SETUP_REC
                        | SIE_STATUS_CONNECTED
                        | SIE_STATUS_RESUME
                        | SIE_STATUS_SUSPENDED
                        | SIE_STATUS_VBUS_DETECTED
                        | if self.on_digital_pads() {
                            LINE_STATE
                        } else {
                            0
                        }
                        | if self.is_rp2350() {
                            SIE_STATUS_ENDPOINT_ERROR | SIE_STATUS_RX_SHORT_PACKET
                        } else {
                            0
                        }
                }
                BUFF_STATUS | BUFF_CPU_SHOULD_HANDLE | EP_ABORT_DONE | EP_STATUS_STALL_NAK => {
                    u32::MAX
                }
                DEV_SM_WATCHDOG if self.is_rp2350() => {
                    DEV_SM_WATCHDOG_FIRED
                        | DEV_SM_WATCHDOG_RESET
                        | DEV_SM_WATCHDOG_ENABLE
                        | DEV_SM_WATCHDOG_LIMIT
                }
                SOF_TIMESTAMP_LAST if self.is_rp2350() => TIMESTAMP_MASK,
                EP_TX_ERROR | EP_RX_ERROR if self.is_rp2350() => u32::MAX,
                o => self.mask(o * 4),
            } == 0
        });
        if !valid
            || self.deadline.is_some()
                && (self.pending.is_none()
                    || self.registers[DEV_SM_WATCHDOG] & DEV_SM_WATCHDOG_ENABLE == 0)
            || check != *self
            || self.edges & !(HOST_EDGES | INTR_DEV_SOF | INTR_DEV_SUSPEND | INTR_DEV_CONN_DIS) != 0
            || (self.queued | self.registers[BUFF_CPU_SHOULD_HANDLE]) & !self.registers[BUFF_STATUS]
                != 0
            || self
                .pending
                .is_some_and(|p| !self.pull_up() || !p.valid(self))
        {
            return Err(StateError::InvalidState("USB controller".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
mod link;
pub use link::{DPRAM, Link, REGS};
