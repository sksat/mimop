//! Shared system port and full-speed cable timing (RP2040 §4.1, RP2350 §12.7).
use super::{Controller, UnsupportedHostMode, Variant, WriteKind, registers::*};
use mimop::components::usb_host::Host;
use mimop::{
    state::{RestoreState, StateError},
    usb::{Status, UsbDevicePort},
};
use std::ops::Range;

pub const REGS: Range<u32> = 0x5011_0000..0x5011_1000;
pub const DPRAM: Range<u32> = 0x5010_0000..0x5010_1000;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Link<const MHZ: u64> {
    pub(super) device: Box<Controller>,
    pub(super) port: Box<super::host::Port>,

    pub host: Host,
    pub cable: bool,
    pub(super) external: bool,
    stopped: u64,
    #[serde(skip)]
    pub due: u64,
    #[serde(skip)]
    pub irq: bool,
}
impl<const MHZ: u64> Link<MHZ> {
    /// The USB RAM of a chip that had no power.
    pub fn clear_ram(&mut self) {
        self.device.dpram_mut().fill(0);
    }
}
impl<const MHZ: u64> Default for Link<MHZ> {
    fn default() -> Self {
        Self {
            port: Default::default(),
            device: Box::new(Controller::new(Self::VARIANT)),
            host: Host::default(),
            cable: false,
            external: false,
            stopped: 0,
            due: u64::MAX,
            irq: false,
        }
    }
}
impl<const MHZ: u64> RestoreState for Link<MHZ> {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.external && (self.port.paired || self.port.peer.is_some() || self.device.hosting())
            || !self.port.valid(&self.device)
            || self.device.variant() != Self::VARIANT
            || (!self.cable && self.host.status() != Status::Detached)
        {
            return Err(StateError::InvalidState("RP USB link".into()));
        }
        self.device.validate_restored()?;
        self.host.validate_restored()
    }
    fn rebuild_caches(&mut self) {
        self.device.rebuild_caches();
        self.host.rebuild_caches();
    }
}

impl Link<125> {
    pub fn rp2040(e2: bool, e3: bool, e4: bool, e5: bool) -> Self {
        let mut link = Self::default();
        link.device.configure_rp2040(e2, e5);
        link.port.e3 = e3;
        link.port.e4 = e4;
        link
    }
    /// Levels of GPIO15 (DP, bit 0) and GPIO16 (DM, bit 1) at the controller.
    pub fn digital_pads(&mut self, levels: u32) {
        self.device.set_digital_pads(levels);
    }
    pub fn corrupt_in_ack(&mut self, e15: bool) -> bool {
        self.device.corrupt_in_ack(e15)
    }
    pub fn errata(&self) -> (bool, bool, bool, bool) {
        match self.device.variant {
            super::Silicon::Early { e2, e5, .. } | super::Silicon::Hung { e2, e5 } => {
                (e2, self.port.e3, self.port.e4, e5)
            }
            _ => (false, self.port.e3, self.port.e4, false),
        }
    }
}
impl<const MHZ: u64> Link<MHZ> {
    const VARIANT: Variant = match MHZ {
        125 => Variant::Rp2040,
        150 => Variant::Rp2350,
        _ => panic!("unsupported RP system clock"),
    };
    pub fn defer(&mut self, n: u64) {
        self.stopped += n;
        self.due = self.due.saturating_add(n);
    }
    pub fn reset(&mut self) {
        self.port.reset();
        self.device.reset();
    }
    pub fn write(
        &mut self,
        addr: u32,
        value: u32,
        kind: WriteKind,
    ) -> Result<(), UnsupportedHostMode> {
        let off = (addr - REGS.start) as usize;
        if off == 4 * SIE_CTRL
            && self.device.hosting()
            && kind != WriteKind::Clr
            && value & SIE_CTRL_START_TRANS != 0
        {
            let ctrl = kind.apply(self.device.registers[SIE_CTRL], value);
            if ctrl & (SIE_CTRL_RECEIVE_DATA | SIE_CTRL_SEND_DATA | SIE_CTRL_SEND_SETUP) == 0
                || ctrl & SIE_CTRL_RECEIVE_DATA != 0 && ctrl & SIE_CTRL_SEND_DATA != 0
            {
                return Err(UnsupportedHostMode);
            }
        }
        self.device.write(off, value, kind)?;
        if off == 0x4c && kind != WriteKind::Clr && self.device.hosting() {
            self.port.command(
                self.device.registers[SIE_CTRL]
                    | (value & (SIE_CTRL_RESET_BUS | SIE_CTRL_STOP_TRANS | SIE_CTRL_START_TRANS)),
            );
        }
        Ok(())
    }
    // Round each absolute deadline once. A write at its tick precedes the token.
    fn tick(bit: u64) -> u64 {
        u64::try_from((u128::from(bit) * u128::from(MHZ)).div_ceil(12)).unwrap_or(u64::MAX)
    }
    fn last_bit(now: u64) -> u64 {
        (u128::from(now) * 12 / u128::from(MHZ)) as u64
    }
    fn first_bit(now: u64) -> u64 {
        if now == 0 {
            0
        } else {
            ((u128::from(now - 1) * 12) / u128::from(MHZ)) as u64 + 1
        }
    }

    pub fn word(&self, addr: u32) -> Option<u32> {
        let offset = (addr - DPRAM.start) as usize;
        Some(u32::from_le_bytes(
            self.device
                .dpram()
                .get(offset..offset + 4)?
                .try_into()
                .ok()?,
        ))
    }
    pub fn write_word(&mut self, addr: u32, value: u32) -> bool {
        let offset = (addr - DPRAM.start) as usize;
        let Some(dst) = self.device.dpram_mut().get_mut(offset..offset + 4) else {
            return false;
        };
        dst.copy_from_slice(&value.to_le_bytes());
        true
    }
    pub fn read(&mut self, addr: u32, now: u64) -> u32 {
        let now = now.saturating_sub(self.stopped);
        let mut result = self
            .device
            .read((addr - REGS.start) as usize, Self::first_bit(now));
        if addr == REGS.start + 4 * SOF_TIMESTAMP_RAW as u32 && self.device.is_rp2350() {
            result = (u128::from(now) * 48 / u128::from(MHZ)) as u32 & TIMESTAMP_MASK;
        }
        if self.device.hosting() && self.device.is_rp2350() {
            result = self
                .port
                .read_status((addr - REGS.start) as usize / 4, result);
        }
        if self.device.hosting() && self.port.resetting() {
            match (addr - REGS.start) as usize / 4 {
                SIE_CTRL => result |= SIE_CTRL_RESET_BUS,
                SIE_STATUS => result &= !12,
                USBPHY_DIRECT => result &= !(7 << 16),
                _ => {}
            }
        }
        self.irq = self.device.irq();
        result
    }
    fn next(&self, bit: u64) -> Option<u64> {
        if self.external {
            return self.device.next_due();
        }
        if self.device.hosting() {
            if self.port.paired && self.port.board.is_none() {
                return None;
            }
            return self.port.next();
        }
        self.host
            .next_due(&*self.device, bit)
            .into_iter()
            .chain(self.device.next_due())
            .min()
    }

    pub fn bus_event(&mut self, now: u64, event: mimop::usb::BusEvent) -> Result<(), &'static str> {
        use mimop::usb::BusEvent::*;
        let at = Self::first_bit(now.saturating_sub(self.stopped));
        if self.device.hosting() {
            return self
                .port
                .inject(event, self.device.registers[LINESTATE_TUNING]);
        }
        if !self.device.pull_up() {
            return Err("USB link detached");
        }
        match event {
            Reset => self.host.reset(&mut *self.device, at),
            Suspend => self.host.pause()?,
            Resume => {
                if !self.host.restart(at) {
                    return Err("USB host is not suspended");
                }
                self.device.resume(at);
            }
            err => {
                let error = match err {
                    Crc => super::BusError::Crc,
                    BitStuff => super::BusError::BitStuff,
                    Timeout => super::BusError::Timeout,
                    Sequence => super::BusError::Sequence,
                    _ => unreachable!(),
                };
                if !self.device.inject_error(error) {
                    return Err("no pending USB transaction");
                }
                self.host.discard_pending();
            }
        }
        Ok(())
    }
    pub fn power_inputs(&mut self, levels: u64) {
        self.device.overcurrent = levels & 0x2492_4924_9249 != 0;
        self.device.vbus = levels & 0x4924_9249_2492 != 0;
        self.device.refresh();
        self.irq = self.device.irq();
    }
    pub fn needs_warning(&self) -> bool {
        self.device.needs_warning()
    }
    pub fn as_gpio(&self) -> bool {
        self.device.registers[super::USB_MUXING] & super::USB_MUXING_USBPHY_AS_GPIO != 0
    }
    pub fn schedule(&mut self, now: u64, clock: bool, stable_at: Option<u64>) {
        let now = now.saturating_sub(self.stopped);
        let stable_at = stable_at.map(|t| t.saturating_sub(self.stopped));
        self.device.set_link(self.cable, clock, self.device.vbus);
        if self.external {
            self.irq = self.device.irq();
            self.due = self
                .device
                .next_due()
                .map(Self::tick)
                .unwrap_or(u64::MAX)
                .min(stable_at.filter(|&t| t > now).unwrap_or(u64::MAX))
                .saturating_add(self.stopped);
            return;
        }
        self.port.schedule(&mut self.device, Self::first_bit(now));
        if std::mem::take(&mut self.device.remote_wake) {
            self.host.restart(Self::first_bit(now));
        }
        if !self.device.pull_up() && self.host.status() != Status::Detached {
            self.host.step(&mut *self.device, Self::first_bit(now));
        }
        self.irq = self.device.irq();
        self.due = if self.cable {
            self.next(Self::first_bit(now))
                .map(Self::tick)
                .unwrap_or(u64::MAX)
                .min(stable_at.filter(|&t| t > now).unwrap_or(u64::MAX))
        } else {
            u64::MAX
        }
        .saturating_add(self.stopped);
    }
    pub fn step(&mut self, now: u64) {
        let now = now.saturating_sub(self.stopped);
        // A slow clk_sys skips bit boundaries. What is due at once belongs to the last one, and
        // would otherwise move on with the clock.
        let passed = Self::last_bit(now);
        if let Some(bit) = self.next(passed)
            && bit <= passed
        {
            if self.device.hosting() {
                self.port.step(&mut self.device, bit);
                return;
            }
            self.device.advance(bit);
            if self.external {
                return;
            }
            if self.host.next_due(&*self.device, bit) == Some(bit) {
                self.host.step(&mut *self.device, bit);
                if self.host.status() == Status::Debounce {
                    self.device.idle = Some(bit.saturating_add(36000));
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absolute_full_speed_deadlines() {
        for bit in 1..=12_000 {
            let tick = Link::<150>::tick(bit);
            assert_eq!(tick, (bit * 25).div_ceil(2));
            assert_eq!(Link::<150>::first_bit(tick), bit);
            assert_eq!(Link::<150>::first_bit(tick + 1), bit + 1);
            assert_eq!(Link::<125>::first_bit(Link::<125>::tick(bit)), bit);
        }
    }
}
