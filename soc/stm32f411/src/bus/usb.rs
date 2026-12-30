//! RM0383 §§6.3, 22.16 and RM0390 §31.15. HCLK ticks map to 12 MHz bit periods.
use super::*;
use crate::rcc::reg;
use mimop_core::usb::{Status, UsbDevicePort, UsbHost};
use mimop_peripheral_ip::usb_host::Host;
use mimop_st_ip::dwc2::{Device, Instance};
const OTGFSEN: u32 = 1 << 7;
const BIT_HZ: u128 = 12_000_000;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Link {
    pub(super) device: Device,
    pub(super) host: Host,
    cable: bool,
    wired: bool,
    #[serde(skip)]
    pub(super) due: Option<Tick>,
}
impl Link {
    pub(super) fn new(instance: Instance) -> Self {
        Self {
            device: Device::new(instance),
            host: Host::default(),
            cable: false,
            wired: false,
            due: None,
        }
    }
}
impl<C: F4Chip> Stm32f4Bus<C> {
    pub fn wire_usb_pa11_pa12(&mut self) {
        self.usb.wired = true;
    }
    pub fn usb_connector(&mut self) -> Option<&mut dyn UsbHost> {
        self.usb.wired.then_some(self)
    }
    pub(crate) fn inherit_usb(&mut self, old: &mut Self) {
        self.usb.wired = old.usb.wired;
        self.usb.cable = old.usb.cable;
        self.usb.host = std::mem::take(&mut old.usb.host);
        self.schedule_usb();
    }
    fn usb_enabled(&self) -> bool {
        self.rcc.read(reg::AHB2ENR) & OTGFSEN != 0 && self.rcc.read(reg::AHB2RSTR) & OTGFSEN == 0
    }
    pub(crate) fn usb_irq(&self) -> bool {
        self.usb_enabled() && self.usb.device.irq()
    }
    pub(super) fn usb_access(&mut self, a: u32, lanes: u32, value: Option<u32>) -> u32 {
        if !self.usb_enabled() {
            return 0;
        }
        let res = if lanes != u32::MAX {
            Err("OTG_FS requires word accesses")
        } else if let Some(v) = value {
            self.usb.device.write(a, v).map(|_| 0)
        } else {
            self.usb.device.read(a)
        };
        self.schedule_usb();
        res.unwrap_or_else(|e| {
            self.attention.set_unsupported(e.into());
            0
        })
    }
    fn usb_bit(&self) -> u64 {
        if self.now.0 == 0 {
            return 0;
        }
        ((u128::from(self.now.0 - 1) * BIT_HZ) / u128::from(self.rcc.clocks().hclk_hz.max(1)) + 1)
            .min(u128::from(u64::MAX)) as u64
    }
    pub(super) fn step_usb(&mut self) {
        let bit = self.usb_bit();
        if let Some(at) = self.usb.host.next_due(&self.usb.device, bit) {
            self.usb.host.step(&mut self.usb.device, at);
        }
        self.schedule_usb();
    }
    pub(super) fn schedule_usb(&mut self) {
        if self.rcc.read(reg::AHB2RSTR) & OTGFSEN != 0 {
            self.usb.device = Device::new(C::OTG_FS);
        }
        self.irq_sample_mask |= IRQ_USB;
        self.events_dirty.set(true);
        let enabled = self.usb_enabled();
        let pa = &self.gpio[0];
        let pads = pa.config(crate::gpio::reg::MODER) >> 22 & 15 == 10
            && pa.config(crate::gpio::reg::AFRH) >> 12 & 255 == 0xaa;
        let clock = self.rcc.usb_clock();
        let now = self.usb_bit();
        let hz = u128::from(self.rcc.clocks().hclk_hz);
        let link = &mut self.usb;
        link.device.set_link(enabled && link.cable, link.cable);
        if link.device.pull_up() && !clock {
            self.attention
                .set_unsupported("OTG_FS requires 48 MHz CK48".into());
        }
        link.device
            .set_link(enabled && link.cable && pads && clock, link.cable);
        if !link.device.pull_up() && link.host.status() != Status::Detached {
            link.host.step(&mut link.device, now);
        }
        link.due = link.host.next_due(&link.device, now).map(|b| {
            Tick(
                (u128::from(b) * hz)
                    .div_ceil(BIT_HZ)
                    .min(u128::from(u64::MAX)) as u64,
            )
        });
    }
}
impl<C: F4Chip> UsbHost for Stm32f4Bus<C> {
    fn cable_plugged(&self) -> bool {
        self.usb.cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.usb.cable = plugged;
        self.schedule_usb();
    }
    fn send(&mut self, b: &[u8]) {
        self.usb.host.send(b);
        self.schedule_usb();
    }
    fn receive(&mut self) -> Vec<u8> {
        self.usb.host.receive().collect()
    }
    fn set_dtr(&mut self, high: bool) {
        self.usb.host.set_dtr(high);
        self.schedule_usb();
    }
    fn status(&self) -> Status {
        self.usb.host.status()
    }
    fn extra_functions(&self) -> u8 {
        self.usb.host.extra_functions()
    }
}
