//! Full-speed host timing. Only the next scheduled exchange enters the SoC event minimum.
use mimop_core::{
    time::Tick,
    usb::{Status, UsbDevicePort},
};
use mimop_peripheral_ip::usb_host::Host;
const BIT_HZ: u128 = 12_000_000;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Link<D> {
    pub device: D,
    pub host: Host,
    pub cable: bool,
    pub wired: bool,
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
            due: None,
            next: None,
        }
    }
    pub fn inherit(&mut self, old: &mut Self) {
        self.wired = old.wired;
        self.cable = old.cable;
        self.host = std::mem::take(&mut old.host);
        if self.host.status() != Status::Detached {
            self.host.step(&mut self.device, 0);
        }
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
        let hz = u128::from(hz.max(1));
        let bit = if now.0 == 0 {
            0
        } else {
            (u128::from(now.0 - 1) * BIT_HZ / hz + 1).min(u128::from(u64::MAX)) as u64
        };
        self.next = self.host.next_due(&self.device, bit);
        self.due = self.next.map(|b| {
            Tick(
                (u128::from(b) * hz)
                    .div_ceil(BIT_HZ)
                    .clamp(u128::from(now.0), u128::from(u64::MAX)) as u64,
            )
        });
    }
}
