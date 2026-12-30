//! RM0433 §§8.7, 57.2, 57.14. MB1364 routes CN13 to OTG2 on PA11/PA12.
use super::*;
use crate::rcc::{
    Output,
    registers::{AHB1ENR, AHB1RSTR, CR, D2CCIP2R},
};
use mimop::{
    state::{RestoreState, StateError},
    usb::{Status, UsbDevicePort, UsbHost},
};
use mimop_stm32_common::ip::{
    dwc2::{Device, Instance},
    usb_link::Link,
};
pub(super) type Port = Link<Device<9>>;
const OTG: [Instance; 2] = [Instance::H7Otg1, Instance::H7Otg2];
const USB33RDY: u32 = 1 << 26;
const HSI48RDY: u32 = 1 << 13;
pub(super) fn ports() -> Box<[Port; 2]> {
    Box::new(std::array::from_fn(|i| {
        Link::new(Device::h7(OTG[i]), i == 1)
    }))
}
impl Stm32h743Bus {
    pub(crate) fn inherit_usb(&mut self, old: &mut Self) {
        self.usb[1].inherit(&mut old.usb[1]);
    }
    pub(crate) fn restore_usb(&mut self) {
        for link in self.usb.iter_mut() {
            link.host.rebuild_caches();
        }
        self.schedule_usb();
    }
    pub(crate) fn validate_usb(&self) -> Result<(), StateError> {
        for (i, link) in self.usb.iter().enumerate() {
            link.host.validate_restored()?;
            if !link.device.valid_for(OTG[i]) || link.wired != (i == 1) || i == 0 && link.cable {
                return Err(StateError::InvalidState("USB OTG".into()));
            }
        }
        Ok(())
    }
    pub(super) fn reset_usb(&mut self) {
        for (i, l) in self.usb.iter_mut().enumerate() {
            l.device = Device::h7(OTG[i]);
            l.schedule(self.now, self.rcc.clocks().cpu_hz);
        }
    }
    fn usb_clock(&self) -> bool {
        let sel = self.rcc.read(D2CCIP2R).unwrap() >> 20 & 3;
        match sel {
            1 | 2 => self
                .rcc
                .pll_output(if sel == 1 { 1 } else { 3 }, Output::Q)
                .is_some_and(|(num, den)| num == 48_000_000 * den),
            3 => self.rcc.read(CR).unwrap() & HSI48RDY != 0,
            _ => false,
        }
    }
    fn usb_enabled(&self, i: usize) -> bool {
        self.rcc.read(AHB1ENR).unwrap() & !self.rcc.read(AHB1RSTR).unwrap() & (1 << (25 + i * 2))
            != 0
    }
    pub(crate) fn usb_irq(&self, i: usize) -> bool {
        self.usb_enabled(i) && self.usb[i].device.irq()
    }
    pub(super) fn schedule_usb(&mut self) {
        self.lines_dirty = true;
        self.usb_lines_dirty = true;
        self.deadline.set(None);
        let clock = self.usb_clock();
        let supply = self.pwr.read(12).unwrap() & USB33RDY != 0;
        for (i, instance) in OTG.into_iter().enumerate() {
            let enabled = self.usb_enabled(i);
            let link = &mut self.usb[i];
            if self.rcc.read(AHB1RSTR).unwrap() & (1 << (25 + 2 * i)) != 0 {
                link.device = Device::h7(instance);
            }
            let (port, dm, af) = if i == 0 { (1, 14, 0xcc) } else { (0, 11, 0xaa) };
            let pins = &self.gpio[port];
            let pads = pins.config(gpio_reg::MODER) >> (2 * dm) & 15 == 10
                && pins.config(gpio_reg::AFRH) >> ((dm - 8) * 4) & 255 == af;
            link.device.set_link(enabled && link.cable, link.cable);
            if link.device.pull_up() && !clock {
                self.attention
                    .set_unsupported_if_absent(|| "OTG requires 48 MHz RCC_D2CCIP2R.USBSEL".into());
            }
            link.device
                .set_link(enabled && link.cable && pads && clock && supply, link.cable);
            link.schedule(self.now, self.rcc.clocks().cpu_hz);
        }
    }
    pub(super) fn usb_access(&mut self, i: usize, a: u32, lanes: u32, value: Option<u32>) -> u32 {
        if !self.usb_enabled(i) {
            return 0;
        }
        let d = &mut self.usb[i].device;
        let res = if lanes != u32::MAX {
            Err("OTG word access required")
        } else if let Some(v) = value {
            d.write(a, v).map(|_| 0)
        } else {
            d.read(a)
        };
        self.schedule_usb();
        res.unwrap_or_else(|e| {
            self.attention
                .set_unsupported_if_absent(|| format!("OTG{} {e} offset {a:#x}", i + 1));
            0
        })
    }
}
impl UsbHost for Stm32h743Bus {
    fn cable_plugged(&self) -> bool {
        self.usb[1].cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.usb[1].cable = plugged;
        self.schedule_usb();
    }
    fn send_capacity(&self) -> usize {
        self.usb[1].host.send_capacity()
    }
    fn send(&mut self, b: &[u8]) -> usize {
        let accepted = self.usb[1].host.send(b);
        self.schedule_usb();
        accepted
    }
    fn receive(&mut self) -> Vec<u8> {
        self.usb[1].host.receive().collect()
    }
    fn set_dtr(&mut self, high: bool) {
        self.usb[1].host.set_dtr(high);
        self.schedule_usb();
    }
    fn status(&self) -> Status {
        self.usb[1].host.status()
    }
    fn extra_functions(&self) -> u8 {
        self.usb[1].host.extra_functions()
    }
}
