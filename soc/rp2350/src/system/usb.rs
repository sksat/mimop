//! RP2350 §12.7. The SIE shares a system port with both cores and DMA.
use super::{Peripherals, Rp2350System, sysctrl};
use mimop::{
    time::Tick,
    usb::{Status, UsbHost},
};

impl Peripherals {
    pub(crate) fn sample_usb_power(&mut self) {
        self.sysctrl
            .usb
            .power_inputs(super::pad_levels(self) & self.io_bank0.func_mask(10));
    }

    pub(crate) fn schedule_usb(&mut self, now: u64) {
        self.sample_usb_power();
        let s = &mut self.sysctrl;
        let now = s.sys_clock.time(now);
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
        let otp = if s.clocks.off & super::gate::REF_OTP == 0 {
            s.rom.otp.due()
        } else {
            u64::MAX
        };
        let time = s
            .usb
            .due
            .min(otp)
            .min(s.rom.powman.due())
            .min(s.clocks.resus.due.unwrap_or(u64::MAX));
        self.window_due = s.sys_clock.tick(time).min(self.sio.interrupts.due());
        if s.clocks.off & super::gate::TRNG == 0 {
            self.window_due = self.window_due.min(s.rom.trng.due());
        }
        if s.clocks.read(0xd0, 0) != 0
            || self.sio.ns_pending()
            || self.sio.fifo.errors()
            || s.rom.powman.read(0x38) & 3 != 0
        {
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
    /// Drive bank 1 USB pins while USBPHY_AS_GPIO is selected.
    pub fn set_usb_gpio_input(&mut self, dp: bool, dm: bool) -> Result<(), &'static str> {
        if !self.periph.sysctrl.usb.as_gpio() {
            return Err("USB pins are owned by the PHY");
        }
        let previous = self.bank1_input();
        self.periph
            .sysctrl
            .io_qspi
            .pins
            .bank
            .pads
            .external(3, u64::from(dp) | u64::from(dm) << 1);
        self.periph.settle_qspi();
        self.sample_bank1(previous);
        self.periph.refresh_irq_poll();
        Ok(())
    }

    pub(crate) fn settle_usb(&mut self) {
        let now = self.current_tick.0;
        let time = self.time().0;
        if self.periph.sysctrl.usb.due <= time {
            self.periph.sysctrl.usb.step(time);
            self.periph.schedule_usb(now);
        }
    }
}
impl Rp2350System {
    /// Starts the chip with BOOTSEL held and copies a UF2 file to the USB drive of the boot ROM
    /// (§5.5). The ROM restarts into the new firmware after the last block.
    pub fn boot_from_usb_drive(&mut self, uf2: &[u8]) -> Result<(), String> {
        if !matches!(self.boot_mode(), crate::bootrom::BootMode::RomFlash(_)) {
            return Err("USB boot needs the boot ROM".into());
        }
        let held = self.bootsel();
        self.set_bootsel(true);
        self.run_pin_reset();
        let result = mimop_rp_common::usb::boot::copy_uf2(self, uf2, |chip| {
            if chip.status() != Status::Detached {
                chip.set_bootsel(held);
            }
            chip.run_until_time(Tick(chip.time().0 + crate::timer::SYS_CLK_HZ / 1_000));
            if chip.is_halted() {
                return Err(chip.debug_summary());
            }
            Ok(())
        });
        self.set_bootsel(held);
        result
    }

    /// RP2350-E12. The caller supplies the clock phase failure. Returns false where it cannot
    /// happen: a clk_sys at least 10 % faster than clk_usb is the workaround.
    pub fn lose_usb_host_status(&mut self) -> bool {
        if !self.errata.has(crate::errata::RP2350_E12)
            || self.periph.sysctrl.usb.due == u64::MAX
            || self.usb_peer_state().is_none()
            || self.periph.sysctrl.sys_clock.hz() >= mimop_rp_common::usb::SAFE_CLK_SYS
        {
            return false;
        }
        self.periph.sysctrl.usb.lose_host_status();
        true
    }
    pub(crate) fn usb_pair_failed(&mut self, msg: &str) {
        self.halted = true;
        self.halt_reason = Some(format!("USB peer: {msg}"));
    }
    pub fn usb_peer_input(&mut self, spec: &str, data: &[u8]) -> Result<(), String> {
        self.periph.sysctrl.usb.peer_input(spec, data)?;
        self.periph.schedule_usb(self.current_tick.0);
        Ok(())
    }
    pub fn usb_peer_state(&self) -> Option<mimop::usb::link::PeerState> {
        self.periph.sysctrl.usb.peer_state()
    }
}
impl UsbHost for Rp2350System {
    fn bus_event(&mut self, event: mimop::usb::BusEvent) -> Result<(), &'static str> {
        self.periph.sysctrl.usb.bus_event(
            self.periph.sysctrl.sys_clock.time(self.current_tick.0),
            event,
        )?;
        self.periph.schedule_usb(self.current_tick.0);
        Ok(())
    }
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

impl mimop_rp_common::usb::Participant<150> for Rp2350System {
    fn link(&mut self) -> &mut mimop_rp_common::usb::Link<150> {
        &mut self.periph.sysctrl.usb
    }
    fn schedule_link(&mut self) {
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn time(&self) -> u64 {
        Rp2350System::time(self).0
    }
    fn cycles(&self) -> u64 {
        self.current_tick.0
    }
    fn step_tick(&mut self) {
        self.step_one();
    }
}
