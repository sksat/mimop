//! Full-speed host timing. Only the next scheduled exchange enters the SoC event minimum.
mod peer;
use crate::components::usb_host::Host;
pub use crate::components::usb_host::duration;
use crate::{
    time::Tick,
    usb::{Status, UsbDevicePort, UsbHost},
};
pub use peer::{Peer, PeerState};
const BIT_HZ: u128 = 12_000_000;

/// CPU ticks to USB bit times. The host counts bits, so a clock change restarts the
/// conversion at the bit already reached instead of rescaling the past.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
struct Timebase {
    tick: u64,
    bit: u64,
    hz: u32,
}
impl Timebase {
    /// First bit boundary at or after `now`.
    fn bit(&self, now: u64) -> u64 {
        let Some(last) = now.saturating_sub(self.tick).checked_sub(1) else {
            return self.bit;
        };
        let bits = u128::from(last) * BIT_HZ / u128::from(self.hz) + 1;
        (u128::from(self.bit) + bits).min(u128::from(u64::MAX)) as u64
    }
    fn tick(&self, bit: u64) -> u64 {
        let bits = u128::from(bit.saturating_sub(self.bit));
        let ticks = (bits * u128::from(self.hz)).div_ceil(BIT_HZ);
        (u128::from(self.tick) + ticks).min(u128::from(u64::MAX)) as u64
    }
    fn set_hz(&mut self, now: u64, hz: u32) {
        if self.hz == 0 {
            self.hz = hz;
        } else if self.hz != hz {
            *self = Self {
                bit: self.bit(now),
                tick: now,
                hz,
            };
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Link<D> {
    pub device: D,
    pub host: Host,
    pub cable: bool,
    pub wired: bool,
    time: Timebase,
    #[serde(skip)]
    pub due: Option<Tick>,
    #[serde(skip)]
    next: Option<u64>,
}
impl<D: UsbDevicePort> Link<D> {
    pub fn new(device: D, wired: bool) -> Self {
        Self {
            device,
            host: Host::default(),
            cable: false,
            wired,
            time: Timebase::default(),
            due: None,
            next: None,
        }
    }
    pub fn inherit(&mut self, old: &mut Self) {
        self.wired = old.wired;
        self.cable = old.cable;
        self.host = std::mem::take(&mut old.host);
        // The inherited host's frame and deadlines are positions in this timebase.
        self.time = old.time;
        if self.host.status() != Status::Detached {
            self.host.step(&mut self.device, 0);
        }
    }
    /// Keep the host at the same USB bit across a bus suspend. Reschedule after resume.
    pub fn pause_for(&mut self, ticks: u64) {
        self.time.tick = self.time.tick.saturating_add(ticks);
    }
    /// Dispatch a scheduled transaction and report a start-of-frame pulse.
    pub fn step_with_sof(&mut self) -> bool {
        self.next
            .take()
            .is_some_and(|bit| self.host.step_with_sof(&mut self.device, bit))
    }
    pub fn step(&mut self) {
        if let Some(bit) = self.next.take() {
            self.host.step(&mut self.device, bit);
        }
    }
    pub fn schedule(&mut self, now: Tick, hz: u32) {
        if !self.device.pull_up() {
            if self.host.status() != Status::Detached {
                self.host.step(&mut self.device, 0);
            }
            self.next = None;
            self.due = None;
            return;
        }
        self.time.set_hz(now.0, hz.max(1));
        self.next = self.host.next_due(&self.device, self.time.bit(now.0));
        self.due = self.next.map(|bit| Tick(self.time.tick(bit).max(now.0)));
    }
}

/// The controller owns cable sensing and the SoC event minimum.
pub trait Controller {
    type Device: UsbDevicePort;
    fn link(&self) -> &Link<Self::Device>;
    fn link_mut(&mut self) -> &mut Link<Self::Device>;
    fn change_cable(&mut self, plugged: bool);
    fn schedule_usb(&mut self);
}
impl<T: Controller> UsbHost for T {
    fn submit(&mut self, transfer: crate::usb::Transfer) -> Result<(), &'static str> {
        self.link_mut().host.submit(transfer)?;
        self.schedule_usb();
        Ok(())
    }
    fn result(&mut self) -> Option<Result<Vec<u8>, crate::usb::Status>> {
        self.link_mut().host.result()
    }
    fn configurations(&self) -> &[Vec<u8>] {
        self.link().host.configurations()
    }
    fn cable_plugged(&self) -> bool {
        self.link().cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.change_cable(plugged);
        self.schedule_usb();
    }
    fn send_capacity(&self) -> usize {
        self.link().host.send_capacity()
    }
    fn send(&mut self, b: &[u8]) -> usize {
        let accepted = self.link_mut().host.send(b);
        self.schedule_usb();
        accepted
    }
    fn receive(&mut self) -> Vec<u8> {
        self.link_mut().host.receive().collect()
    }
    fn set_dtr(&mut self, high: bool) {
        self.link_mut().host.set_dtr(high);
        self.schedule_usb();
    }
    fn status(&self) -> Status {
        self.link().host.status()
    }
    fn extra_functions(&self) -> u8 {
        self.link().host.extra_functions()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_changes_keep_the_bit_count_and_later_deadlines() {
        let mut time = Timebase::default();
        time.set_hz(0, 16_000_000);
        assert_eq!((time.bit(0), time.bit(1), time.bit(16_000)), (0, 1, 12_000));
        assert_eq!(time.tick(12_000), 16_000);
        time.set_hz(16_000, 96_000_000);
        assert_eq!(time.bit(16_000), 12_000);
        assert_eq!(time.tick(24_000), 16_000 + 96_000);
        time.set_hz(16_000 + 96_000, 48_000_000);
        assert_eq!(time.tick(36_000), 16_000 + 96_000 + 48_000);
    }

    #[test]
    fn suspend_preserves_the_bit_position() {
        let mut link = Link::new(crate::components::usb_host::tests::Script::new(1), true);
        link.time.set_hz(0, 64_000_000);
        let bit = link.time.bit(101);
        link.pause_for(960_000);
        assert_eq!(link.time.bit(960_101), bit);
    }
    #[test]
    fn a_core_reset_keeps_the_timebase_of_the_inherited_host() {
        let mut old = Link::new(crate::components::usb_host::tests::Script::new(1), true);
        old.time.set_hz(0, 16_000_000);
        old.time.set_hz(16_000, 96_000_000);
        let mut new = Link::new(crate::components::usb_host::tests::Script::new(1), true);
        new.inherit(&mut old);
        assert_eq!(new.time.bit(16_000), 12_000);
        assert_eq!(new.time.tick(24_000), 16_000 + 96_000);
    }

    #[test]
    fn restore_recomputes_the_pending_exchange() {
        let mut link = Link::new(crate::components::usb_host::tests::Script::new(1), true);
        link.cable = true;
        link.schedule(Tick(0), 64_000_000);
        link.step();
        link.schedule(Tick(0), 64_000_000);
        let bytes = postcard::to_allocvec(&link).unwrap();
        let mut restored: Link<crate::components::usb_host::tests::Script> =
            postcard::from_bytes(&bytes).unwrap();
        assert_eq!(restored.due, None);
        restored.schedule(Tick(500), 64_000_000);
        assert_eq!(link, restored);
    }

    #[test]
    fn a_deadline_maps_back_to_its_bit() {
        for hz in [12_000_000, 16_000_000, 72_000_000, 84_000_000, 400_000_000] {
            let mut time = Timebase::default();
            time.set_hz(0, 8_000_000);
            time.set_hz(1_234, hz);
            for bit in [2_000, 2_001, 12_345, 1_000_003] {
                assert_eq!(time.bit(time.tick(bit)), bit, "{hz} Hz");
            }
        }
    }
}
