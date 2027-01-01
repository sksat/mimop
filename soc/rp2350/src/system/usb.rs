//! RP2350 §12.7. The SIE shares a system port with both cores and DMA.
use super::{Peripherals, Rp2350System, sysctrl};
use mimop::usb::{Status, UsbHost};

impl Peripherals {
    pub(crate) fn sample_usb_power(&mut self) {
        self.sysctrl
            .usb
            .power_inputs(super::pad_levels(self) & self.io_bank0.func_mask(10));
    }

    pub(crate) fn schedule_usb(&mut self, now: u64) {
        self.sample_usb_power();
        let s = &mut self.sysctrl;
        let clock = s.usb.cable
            && s.clocks.off & super::gate::USB == 0
            && s.resets.reset & sysctrl::RESET_USBCTRL == 0
            && s.clocks
                .frequency_hz(sysctrl::Clock::Usb, &s.pll_sys, &s.pll_usb, &s.xosc, now)
                == Some(48_000_000);
        s.usb.schedule(now, clock, s.xosc.stable_at());
        self.refresh_irq_poll();
    }
    pub(crate) fn refresh_irq_poll(&mut self) {
        let s = &self.sysctrl;
        self.window_due = s
            .usb
            .due
            .min(s.rom.powman.due())
            .min(self.sio.interrupts.due());
        if self.sio.fifo.errors() || s.rom.powman.read(0x38) & 3 != 0 {
            self.window_due = 0;
        }
        self.irq_poll = if self.apb_active
            || s.usb.irq
            || self.io_bank0.irq_enabled()
            || s.io_qspi.pins.bank.irq_enabled()
        {
            0
        } else {
            self.window_due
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
    }
}
impl UsbHost for Rp2350System {
    fn submit(&mut self, transfer: mimop::usb::Transfer) -> Result<(), &'static str> {
        self.periph.sysctrl.usb.host.submit(transfer)?;
        self.periph.schedule_usb(self.current_tick.0);
        Ok(())
    }
    fn result(&mut self) -> Option<Result<Vec<u8>, mimop::usb::Status>> {
        self.periph.sysctrl.usb.host.result()
    }
    fn configurations(&self) -> &[Vec<u8>] {
        self.periph.sysctrl.usb.host.configurations()
    }
    fn cable_plugged(&self) -> bool {
        self.periph.sysctrl.usb.cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.periph.sysctrl.usb.cable = plugged;
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn send_capacity(&self) -> usize {
        self.periph.sysctrl.usb.host.send_capacity()
    }
    fn send(&mut self, bytes: &[u8]) -> usize {
        let accepted = self.periph.sysctrl.usb.host.send(bytes);
        self.periph.schedule_usb(self.current_tick.0);
        accepted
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
