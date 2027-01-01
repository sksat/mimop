//! RM0351 §§6.4, 47.15. The L476 has no HSI48 source.
use super::*;
use crate::rcc::bit::{MSIRDY, PLLRDY, PLLSAI1RDY};
use mimop::usb::{Status, UsbDevicePort, UsbHost};
use mimop_stm32_common::ip::dwc2::{Device, Instance};
const OTGFS: u8 = 12;
const USV: u32 = 1 << 10;
impl Stm32l476Bus {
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
    pub(super) fn usb_enabled(&self) -> bool {
        self.rcc.gate(AHB2ENR, OTGFS)
    }
    fn usb_clock(&self) -> bool {
        let cr = self.rcc.read(CR);
        match self.rcc.read(CCIPR) >> 26 & 3 {
            1 => cr & PLLSAI1RDY != 0 && self.rcc.pllsai1_q_hz() == Some(48_000_000),
            2 => cr & PLLRDY != 0 && self.rcc.pll_q_hz() == Some(48_000_000),
            3 => cr & MSIRDY != 0 && self.rcc.msi_hz() == 48_000_000,
            _ => false,
        }
    }
    pub(super) fn schedule_usb(&mut self) {
        if self.rcc.read(AHB2RSTR) & (1 << OTGFS) != 0 {
            self.usb.device = Device::new(Instance::L476Fs);
        }
        self.dirty.usb = true;
        self.deadline.set(None);
        let enabled = self.usb_enabled() && self.usb.cable;
        let pa = &self.gpio[0];
        let pads = pa.config(crate::gpio::reg::MODER) >> 22 & 15 == 10
            && pa.config(crate::gpio::reg::AFRH) >> 12 & 255 == 0xaa;
        let clock = self.usb_clock();
        let vbus = self.usb.cable;
        self.usb.device.set_link(enabled, vbus);
        if self.usb.device.pull_up() && !clock {
            self.attention
                .set_unsupported("OTG_FS requires 48 MHz CLK48SEL".into());
        }
        self.usb.device.set_link(
            enabled && pads && clock && self.pwr.read(crate::pwr::reg::CR2) & USV != 0,
            vbus,
        );
        self.usb.schedule(self.now, self.rcc.hclk_hz());
    }
    pub(super) fn usb_access(&mut self, a: u32, lanes: u32, value: Option<u32>) -> u32 {
        let result = if lanes != u32::MAX {
            Err("OTG_FS requires word accesses")
        } else if let Some(v) = value {
            self.usb.device.write(a, v).map(|_| 0)
        } else {
            self.usb.device.read(a)
        };
        self.schedule_usb();
        result.unwrap_or_else(|e| {
            self.attention
                .set_unsupported(format!("{e} offset {a:#x} {value:?}"));
            0
        })
    }
}
impl UsbHost for Stm32l476Bus {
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
