//! RP2350 §12.7. The SIE shares a system port with both cores and DMA.
use super::{Peripherals, Rp2350System, sysctrl};
use mimop_core::usb::{Status, UsbHost};

impl Peripherals {
    pub(crate) fn schedule_usb(&mut self, now: u64) {
        let s = &mut self.sysctrl;
        let clock = s.usb.cable
            && s.resets.reset & sysctrl::RESET_USBCTRL == 0
            && s.clocks
                .frequency_hz(sysctrl::Clock::Usb, &s.pll_sys, &s.pll_usb, &s.xosc, now)
                == Some(48_000_000);
        s.usb.schedule(now, clock, s.xosc.stable_at());
        self.irq_poll = if self.apb_active || s.usb.irq {
            0
        } else {
            s.usb.due
        };
    }
}
impl Rp2350System {
    pub(super) fn settle_usb(&mut self) {
        let now = self.current_tick.0;
        if self.periph.sysctrl.usb.due <= now {
            self.periph.sysctrl.usb.step(now);
            self.periph.schedule_usb(now);
        }
        if self.periph.sysctrl.usb.irq {
            self.pend_level_irq(14);
        }
    }
}
impl UsbHost for Rp2350System {
    fn cable_plugged(&self) -> bool {
        self.periph.sysctrl.usb.cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.periph.sysctrl.usb.cable = plugged;
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn send(&mut self, bytes: &[u8]) {
        self.periph.sysctrl.usb.host.send(bytes);
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn receive(&mut self) -> Vec<u8> {
        self.periph.sysctrl.usb.host.receive().collect()
    }
    fn set_dtr(&mut self, high: bool) {
        self.periph.sysctrl.usb.host.set_dtr(high);
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn status(&self) -> Status {
        self.periph.sysctrl.usb.host.status()
    }
    fn extra_functions(&self) -> u8 {
        self.periph.sysctrl.usb.host.extra_functions()
    }
}

#[cold]
pub(super) fn dma_error(
    dma: &mut super::DmaControllerN<16>,
    channel: usize,
    kind: mimop_core::fault::DmaBusErrorKind,
) -> super::DmaStepOutcome {
    dma.inject_bus_error(channel as u8, kind)
        .expect("DMA selected a busy channel");
    dma.settle();
    super::DmaStepOutcome {
        escape: true,
        ..Default::default()
    }
}
