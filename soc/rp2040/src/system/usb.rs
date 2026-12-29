//! RP2040 §2.1 and §4.1.2.7. DMA and both cores share the system port.
//! The SIE uses the other port and adds no wait states to system accesses.
use super::{Peripherals, Rp2040System, StepEffects, WriteKind};
use mimop_core::{
    state::{RestoreState, StateError},
    usb::{Status, UsbDevicePort, UsbHost},
};
use mimop_peripheral_ip::usb_host::Host;
use mimop_rp_common::usb::{Controller, Variant};
use std::ops::Range;

pub(super) const REGS: Range<u32> = 0x5011_0000..0x5011_1000;
pub(super) const DPRAM: Range<u32> = 0x5010_0000..0x5010_1000;
pub(super) const RESET_USBCTRL: u32 = 1 << 24;
pub(super) const USBCTRL_IRQ: u8 = 5;
pub(super) const HOST_MODE: u32 = 1 << 11;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Link {
    device: Box<Controller>,
    host: Host,
    cable: bool,
    #[serde(skip)]
    pub(super) due: u64,
    #[serde(skip)]
    pub(super) irq: bool,
}
impl Default for Link {
    fn default() -> Self {
        Self {
            device: Box::new(Controller::new(Variant::Rp2040)),
            host: Host::default(),
            cable: false,
            due: u64::MAX,
            irq: false,
        }
    }
}
impl RestoreState for Link {
    fn validate_restored(&self) -> Result<(), StateError> {
        if self.device.variant() != Variant::Rp2040
            || (!self.cable && self.host.status() != Status::Detached)
        {
            return Err(StateError::InvalidState("RP2040 USB link".into()));
        }
        self.device.validate_restored()?;
        self.host.validate_restored()
    }
    fn rebuild_caches(&mut self) {
        self.device.rebuild_caches();
        self.host.rebuild_caches();
    }
}

// Round each absolute deadline once. A write at its tick precedes the token.
fn tick(bit: u64) -> u64 {
    u64::try_from((u128::from(bit) * 125).div_ceil(12)).unwrap_or(u64::MAX)
}
fn first_bit(now: u64) -> u64 {
    if now == 0 {
        0
    } else {
        ((u128::from(now - 1) * 12) / 125) as u64 + 1
    }
}

impl Link {
    pub(super) fn word(&self, addr: u32) -> Option<u32> {
        let offset = (addr - DPRAM.start) as usize;
        Some(u32::from_le_bytes(
            self.device
                .dpram()
                .get(offset..offset + 4)?
                .try_into()
                .ok()?,
        ))
    }
    pub(super) fn write_word(&mut self, addr: u32, value: u32) -> bool {
        let offset = (addr - DPRAM.start) as usize;
        let Some(dst) = self.device.dpram_mut().get_mut(offset..offset + 4) else {
            return false;
        };
        dst.copy_from_slice(&value.to_le_bytes());
        true
    }
    pub(super) fn read(&mut self, addr: u32, now: u64) -> u32 {
        let result = self
            .device
            .read((addr - REGS.start) as usize, first_bit(now));
        self.irq = self.device.irq();
        result
    }
    fn next(&self, now: u64) -> Option<u64> {
        self.host
            .next_due(&*self.device, first_bit(now))
            .into_iter()
            .chain(self.device.next_due())
            .min()
    }
}
impl Peripherals {
    pub(super) fn reset_usb(&mut self, now: u64) {
        self.usb.device.reset();
        self.schedule_usb(now);
    }
    pub(super) fn schedule_usb(&mut self, now: u64) {
        let link = &mut self.usb;
        let clock = link.cable
            && self.resets.read(0) & RESET_USBCTRL == 0
            && self
                .clocks
                .usb_48mhz(&self.pll_sys, &self.pll_usb, self.xosc.stable(now));
        link.device.set_link(link.cable, clock, false);
        if !link.device.pull_up() && link.host.status() != Status::Detached {
            link.host.step(&mut *link.device, first_bit(now));
        }
        link.irq = link.device.irq();
        link.due = if link.cable {
            link.next(now).map(tick).unwrap_or(u64::MAX).min(
                self.xosc
                    .stable_at()
                    .filter(|&t| t > now)
                    .unwrap_or(u64::MAX),
            )
        } else {
            u64::MAX
        };
    }
    pub(super) fn step_usb(&mut self, now: u64) {
        let link = &mut self.usb;
        if let Some(bit) = link.next(now)
            && tick(bit) <= now
        {
            link.device.advance(bit);
            if link.host.next_due(&*link.device, bit) == Some(bit) {
                link.host.step(&mut *link.device, bit);
            }
        }
        self.schedule_usb(now);
    }
    pub(super) fn write_usb(
        &mut self,
        addr: u32,
        value: u32,
        kind: WriteKind,
        now: u64,
        effects: &mut StepEffects,
    ) -> bool {
        if DPRAM.contains(&addr) {
            if !self.usb.write_word(addr, value) {
                return false;
            }
        } else if self.resets.read(0) & RESET_USBCTRL == 0
            && self
                .usb
                .device
                .write((addr - REGS.start) as usize, value, kind)
                .is_err()
        {
            effects.cpu_flags |= HOST_MODE;
        }
        effects.batch_break = true;
        self.schedule_usb(now);
        true
    }
}
impl UsbHost for Rp2040System {
    fn cable_plugged(&self) -> bool {
        self.periph.usb.cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.periph.usb.cable = plugged;
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn send(&mut self, bytes: &[u8]) {
        self.periph.usb.host.send(bytes);
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn receive(&mut self) -> Vec<u8> {
        self.periph.usb.host.receive().collect()
    }
    fn set_dtr(&mut self, high: bool) {
        self.periph.usb.host.set_dtr(high);
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn status(&self) -> Status {
        self.periph.usb.host.status()
    }
    fn extra_functions(&self) -> u8 {
        self.periph.usb.host.extra_functions()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop_core::time::Tick;

    #[test]
    fn clock_loss_detaches_and_restarts_debounce() {
        let mut sys = Rp2040System::new();
        sys.set_cable(true);
        let mut bus = sys.make_dma_bus();
        assert!(bus.write32(0x4000_f000, RESET_USBCTRL | (1 << 13)));
        assert!(bus.write32(0x4002_400c, 0));
        assert!(bus.write32(0x4002_4000, 0xfab000));
        assert!(bus.write32(0x4002_c008, 120));
        assert!(bus.write32(0x4002_c00c, 0x65000));
        assert!(bus.write32(0x4002_c004, 4));
        assert!(bus.write32(REGS.start + 0x40, 1));
        assert!(bus.write32(REGS.start + 0x74, 1));
        assert!(bus.write32(REGS.start + 0x4c, 1 << 16));
        assert_eq!(sys.periph.usb.due, u64::MAX);
        assert!(sys.make_dma_bus().write32(0x4000_8054, 1 << 11));
        sys.periph.step_usb(0);
        assert_eq!(sys.status(), Status::Debounce);
        assert_eq!(sys.periph.usb.due, 12_500_000);
        assert!(sys.make_dma_bus().write32(0x4002_e004, 1));
        assert_eq!(sys.status(), Status::Detached);
        assert_eq!(sys.periph.usb.due, u64::MAX);
        assert!(sys.make_dma_bus().write32(0x4002_f004, 1));
        assert_eq!(sys.periph.usb.due, 0);
    }

    #[test]
    fn dma_lanes_reset_and_level_irq() {
        let mut sys = Rp2040System::new();
        sys.core0.cpu.pc = 0x2000_0000;
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        let mut bus = sys.make_dma_bus();
        assert_eq!(bus.read32(REGS.start + 0x84), Some(0x1f1f));
        assert!(bus.write32(DPRAM.start, 0x1234_5678));
        assert!(bus.write16(DPRAM.start + 2, 0xface));
        assert!(bus.write8(DPRAM.start + 1, 0xba));
        assert_eq!(bus.read32(DPRAM.start), Some(0xface_ba78));
        assert_eq!(bus.read32(DPRAM.end), None);
        assert!(bus.write32(0x4000_f000, 1 << 24));
        assert!(bus.write32(REGS.start + 0x2094, 1 << 4));
        sys.run_until(Tick(2));
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 5), 0);
        sys.core0.scs.nvic.clear_pending(5);
        sys.step_one();
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 5), 0);
        assert!(sys.make_dma_bus().write32(0x4000_e000, 1 << 24));
        sys.core0.scs.nvic.clear_pending(5);
        sys.step_one();
        assert_eq!(sys.core0.scs.nvic.pending() & (1 << 5), 0);
        assert_eq!(sys.make_dma_bus().read32(DPRAM.start), Some(0xface_ba78));
        assert_eq!(sys.periph.usb.due, u64::MAX);
    }
}
