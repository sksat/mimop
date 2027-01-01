//! RM0008 §§7.3, 23.2, 23.5. Blue Pill R10 connects D+ before firmware starts.
use super::*;
use mimop::usb::{Status, UsbHost};
use rcc::reg::{APB1ENR, APB1RSTR, CFGR, CR};
const USBEN: u32 = 1 << 23;
const CANEN: u32 = 1 << 25;
const USBPRE: u32 = 1 << 22;
impl Stm32f103Bus {
    pub(crate) fn inherit_cables(&mut self, old: &mut Self) {
        self.usb.inherit(&mut old.usb);
        self.can.inherit(&mut old.can);
        self.schedule_usb();
    }
    fn usb_enabled(&self) -> bool {
        self.rcc.read(APB1ENR) & USBEN != 0 && self.rcc.read(APB1RSTR) & USBEN == 0
    }
    pub(super) fn usb_irq(&self) -> bool {
        self.usb_enabled() && self.usb.device.irq()
    }
    fn usb_clock(&self) -> bool {
        let pll = if self.rcc.read(CFGR) & USBPRE != 0 {
            48_000_000
        } else {
            72_000_000
        };
        self.rcc.read(CR) & rcc::bit::CR_PLLRDY != 0 && self.rcc.pll_hz() == Some(pll)
    }
    pub(super) fn schedule_usb(&mut self) {
        if self.rcc.read(APB1RSTR) & USBEN != 0 {
            self.usb.device = Default::default();
        }
        let enabled = self.usb_enabled();
        let can = self.rcc.read(APB1ENR) & CANEN != 0;
        let clock = self.usb_clock();
        let connected = self.usb.cable && self.gpio[0].drive()[12] != PinDrive::Low;
        if enabled && can {
            self.attention
                .set_unsupported("USB and CAN1 share PMA".into());
        } else if enabled && connected && !clock && self.usb.device.active() {
            self.attention
                .set_unsupported("USB requires 48 MHz PLL/USBPRE".into());
        }
        self.usb.device.set_link(connected);
        let pads = (11..=12).all(|pin| self.gpio[0].pin_mode(pin) == PinMode::InputFloating);
        self.usb.device.set_clock(enabled && clock && !can && pads);
        self.usb.schedule(self.now, self.rcc.clocks().hclk_hz);
        self.events_dirty.set(true);
        self.dirty_lines |= USB;
    }
    pub(super) fn usb_access(&mut self, a: u16, lanes: u32, v: Option<u32>) -> u32 {
        if !self.usb_enabled() {
            return 0;
        }
        let result = if !matches!(lanes, 0xffff | u32::MAX) {
            Err("USB requires halfword access")
        } else if let Some(v) = v {
            self.usb.device.write(a, v as u16).map(|_| 0)
        } else {
            self.usb.device.read(a)
        };
        if v.is_some() {
            self.schedule_usb();
        }
        u32::from(result.unwrap_or_else(|e| {
            self.attention
                .set_unsupported(format!("{e} at USB offset {a:#x}"));
            0
        }))
    }
}
impl UsbHost for Stm32f103Bus {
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
