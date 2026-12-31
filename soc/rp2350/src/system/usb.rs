//! RP2350 §12.7. The SIE shares a system port with both cores and DMA.
use super::{Peripherals, Rp2350System, sysctrl};
use mimop::usb::{Status, UsbHost};

impl Peripherals {
    // USB and TIMER0 share the same pauses during oscillator DORMANT.
    pub(crate) fn active_tick(&self, now: u64) -> u64 {
        now.saturating_sub(self.timer0.stopped)
    }
    pub(crate) fn schedule_usb(&mut self, now: u64) {
        let s = &mut self.sysctrl;
        let clock = s.usb.cable
            && s.resets.reset & sysctrl::RESET_USBCTRL == 0
            && s.clocks
                .frequency_hz(sysctrl::Clock::Usb, &s.pll_sys, &s.pll_usb, &s.xosc, now)
                == Some(48_000_000);
        let paused = self.timer0.stopped;
        s.usb.schedule(
            now.saturating_sub(paused),
            clock,
            s.xosc.stable_at().map(|t| t.saturating_sub(paused)),
        );
        s.usb.due = s.usb.due.saturating_add(paused);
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
            self.periph.sysctrl.usb.step(self.periph.active_tick(now));
            self.periph.schedule_usb(now);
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
