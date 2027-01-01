//! RM0383 §§6.3, 22.16 and RM0390 §31.15. HCLK ticks map to 12 MHz bit periods.
use super::*;
use crate::rcc::reg;
use mimop::usb::{Status, UsbDevicePort, UsbHost};
use mimop_stm32_common::ip::dwc2::Device;
const OTGFSEN: u32 = 1 << 7;
pub(super) type Link = mimop_stm32_common::ip::usb_link::Link<Device>;
impl<C: F4Chip> Stm32f4Bus<C> {
    pub fn wire_usb_pa11_pa12(&mut self) {
        self.usb.wired = true;
    }
    pub fn usb_connector(&mut self) -> Option<&mut dyn UsbHost> {
        self.usb.wired.then_some(self)
    }
    pub(crate) fn inherit_cables(&mut self, old: &mut Self) {
        self.usb.inherit(&mut old.usb);
        self.can.inherit(&mut old.can);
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
    pub(super) fn schedule_usb(&mut self) {
        if self.rcc.read(reg::AHB2RSTR) & OTGFSEN != 0 {
            self.usb.device = Device::new(C::OTG_FS);
        }
        let enabled = self.usb_enabled();
        let pa = &self.gpio[0];
        let pads = pa.config(crate::gpio::reg::MODER) >> 22 & 15 == 10
            && pa.config(crate::gpio::reg::AFRH) >> 12 & 255 == 0xaa;
        let clock = self.rcc.usb_clock();
        let link = &mut self.usb;
        link.device.set_link(enabled && link.cable, link.cable);
        if link.device.pull_up() && !clock {
            self.attention
                .set_unsupported("OTG_FS requires 48 MHz CK48".into());
        }
        link.device
            .set_link(enabled && link.cable && pads && clock, link.cable);
        link.schedule(self.now, self.rcc.clocks().hclk_hz);
        self.refresh_auxiliary(IRQ_USB);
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
    fn send_capacity(&self) -> usize {
        self.usb.host.send_capacity()
    }
    fn send(&mut self, b: &[u8]) -> usize {
        let accepted = self.usb.host.send(b);
        self.schedule_usb();
        accepted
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
