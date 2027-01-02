//! RP2040 §2.1 and §4.1.2.7. DMA and both cores share the system port.
//! The SIE uses the other port and adds no wait states to system accesses.
use super::{ArbitratedBus, MasterId, Peripherals, Rp2040System, StepEffects, WriteKind};
use mimop::bus::{BusAccessor, BusError};
use mimop::{
    time::Tick,
    usb::{Status, UsbHost},
};
pub(super) use mimop_rp_common::usb::{DPRAM, REGS};
pub(super) type Link = mimop_rp_common::usb::Link<125>;
pub(super) const RESET_USBCTRL: u32 = 1 << 24;
pub(super) const USBCTRL_IRQ: u8 = 5;
pub(super) const HOST_MODE: u32 = 1 << 11;

impl Peripherals {
    pub(crate) fn sample_usb_power(&mut self) {
        let inputs = self.io_bank0.inputs(self.sio.gpio.input().into());
        self.usb.power_inputs(inputs & self.io_bank0.func_mask(9));
        // Function 8 is not in the function table of the datasheet. pico_fix of the SDK uses it
        // for the workaround of RP2040-E5.
        let pads = inputs & self.io_bank0.func_mask(8);
        self.usb.digital_pads((pads >> 15) as u32 & 3);
    }

    pub(super) fn reset_usb(&mut self, now: u64) {
        self.usb.reset();
        self.schedule_usb(now);
    }
    pub(super) fn schedule_usb(&mut self, now: u64) {
        self.sample_usb_power();
        let now = self.sys_clock.time(now);
        let link = &mut self.usb;
        let clock = link.cable
            && self.clocks.off & super::gate::USB == 0
            && self.resets.read(0) & RESET_USBCTRL == 0
            && self
                .clocks
                .usb_48mhz(&self.pll_sys, &self.pll_usb, self.xosc.stable(now));
        link.schedule(now, clock, self.xosc.stable_at());
    }
    pub(super) fn step_usb(&mut self, now: u64) {
        self.usb.step(self.sys_clock.time(now));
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
            && self.usb.write(addr, value, kind).is_err()
        {
            effects.cpu_flags |= HOST_MODE;
        }
        if self.usb.needs_warning() {
            self.leniency.record(crate::leniency::Leniency::UsbPhy)
        }
        effects.gpio_dirty |= matches!(addr, 0x5011004c | 0x50110078);
        effects.batch_break = true;
        self.schedule_usb(now);
        true
    }
}
impl Rp2040System {
    /// Inject the VL805 bit-stuff error replacing an IN acknowledgement (B.5.5).
    /// Returns false outside the pending IN transaction.
    pub fn corrupt_usb_in_ack(&mut self) -> bool {
        let pending = self
            .periph
            .usb
            .corrupt_in_ack(self.errata.has(crate::errata::RP2040_E15));
        if pending {
            self.periph.schedule_usb(self.current_tick.0);
        }
        pending
    }
}
impl Rp2040System {
    /// RP2040-E16. The caller supplies the clock phase failure. Returns false where it cannot
    /// happen: a clk_sys at least 10 % faster than clk_usb is the workaround.
    pub fn lose_usb_host_status(&mut self) -> bool {
        if !self.errata.has(crate::errata::RP2040_E16)
            || self.periph.usb.due == u64::MAX
            || self.usb_peer_state().is_none()
            || self.periph.sys_clock.hz() >= mimop_rp_common::usb::SAFE_CLK_SYS
        {
            return false;
        }
        self.periph.usb.lose_host_status();
        true
    }
    pub(crate) fn usb_pair_failed(&mut self, msg: &str) {
        self.halted = true;
        self.halt_reason = Some(format!("USB peer: {msg}"));
    }
    pub fn usb_peer_input(&mut self, spec: &str, data: &[u8]) -> Result<(), String> {
        self.periph.usb.peer_input(spec, data)?;
        self.periph.schedule_usb(self.current_tick.0);
        Ok(())
    }
    pub fn usb_peer_state(&self) -> Option<mimop::usb::link::PeerState> {
        self.periph.usb.peer_state()
    }
}
impl UsbHost for Rp2040System {
    fn bus_event(&mut self, event: mimop::usb::BusEvent) -> Result<(), &'static str> {
        self.periph.usb.bus_event(self.time().0, event)?;
        self.periph.schedule_usb(self.current_tick.0);
        Ok(())
    }
    fn submit(&mut self, transfer: mimop::usb::Transfer) -> Result<(), &'static str> {
        self.periph.usb.host.submit(transfer)?;
        self.periph.schedule_usb(self.current_tick.0);
        Ok(())
    }
    fn result(&mut self) -> Option<Result<Vec<u8>, mimop::usb::Status>> {
        self.periph.usb.host.result()
    }
    fn configurations(&self) -> &[Vec<u8>] {
        self.periph.usb.host.configurations()
    }
    fn cable_plugged(&self) -> bool {
        self.periph.usb.cable
    }
    fn set_cable(&mut self, plugged: bool) {
        self.periph.usb.cable = plugged;
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn send_capacity(&self) -> usize {
        self.periph.usb.host.send_capacity()
    }
    fn send(&mut self, bytes: &[u8]) -> usize {
        let accepted = self.periph.usb.host.send(bytes);
        self.periph.schedule_usb(self.current_tick.0);
        accepted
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
    use mimop::time::Tick;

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
        assert_eq!(sys.periph.usb.due, 375000);
        sys.periph.step_usb(375000);
        assert_eq!(sys.periph.usb.due, 12_500_000);
        assert!(sys.make_dma_bus().write32(0x4000_b0a4, 1 << 10));
        assert_eq!(sys.status(), Status::Detached);
        assert!(sys.make_dma_bus().write32(0x4000_a0a4, 1 << 10));
        sys.periph.step_usb(0);
        assert_eq!(sys.status(), Status::Debounce);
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

// RP2040 §4.1.2.9.1–2. SRAM firmware writes SETUP, EPx and SIE then spins.
#[test]
fn register_firmware_partitions() {
    use mimop::{state::SaveState, time::Tick};
    let mut sys = Rp2040System::new();
    sys.usb_peer_input("cdc", &[]).unwrap();
    let mut code = Vec::new();
    for (addr, x) in [
        (0x4000_f000u32, RESET_USBCTRL | (1 << 13)),
        (0x4002400c, 0),
        (0x40024000, 0xfab000),
        (0x4002c008, 120),
        (0x4002c00c, 0x65000),
        (0x4002c004, 4),
        (0x40008054, 1 << 11),
        (REGS.start + 0x74, 1),
        (REGS.start + 0x40, 3),
        (DPRAM.start, 0x01000680),
        (DPRAM.start + 4, 8 << 16),
        (DPRAM.start + 128, 0x6408),
        (DPRAM.start + 256, 0xa0000180),
        (REGS.start + 0x4c, 0x8e0b),
        (REGS.start + 0x4c, 0x8e00),
    ] {
        for ins in [0x4901u16, 0x4802, 0x6008, 0xe003] {
            code.extend(ins.to_le_bytes());
        }
        code.extend(addr.to_le_bytes());
        code.extend(x.to_le_bytes());
    }
    code.extend(0xe7feu16.to_le_bytes());
    sys.core0.cpu.pc = 0x20000000;
    sys.bus.sram_mut().load(0x20000000, &code);
    let mut copy = Rp2040System::new();
    copy.restore_state(&sys.save_state().unwrap()).unwrap();
    let mut seed = 97u32;
    let mut restored = false;
    while sys.current_tick.0 < 5000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let limit = Tick(sys.current_tick.0 + u64::from(seed % 509 + 1));
        while sys.current_tick < limit {
            sys.step_one().unwrap();
        }
        copy.run_until(limit);
        if !restored && limit.0 > 700 {
            copy.restore_state(&sys.save_state().unwrap()).unwrap();
            restored = true;
        }
        assert_eq!(sys.periph.usb, copy.periph.usb);
    }
    assert_eq!(sys.periph.usb.word(DPRAM.start + 128), Some(0xe008));
    assert_eq!(sys.save_state().unwrap(), copy.save_state().unwrap());
}

// RP2040 §4.1.2.8–9. Both CPUs run from SRAM on one 125 MHz timebase.
#[test]
fn board_pair_setup() {
    use mimop_rp_common::usb::Pair;
    let mut boards = [Rp2040System::new(), Rp2040System::new()];
    for (i, s) in boards.iter_mut().enumerate() {
        s.core0.cpu.pc = 0x20000000;
        s.bus.sram_mut().load(0x20000000, &0xe7feu16.to_le_bytes());
        let mut bus = s.make_dma_bus();
        for (a, v) in [
            (0x4000_f000, RESET_USBCTRL | (1 << 13)),
            (0x4002400c, 0),
            (0x40024000, 0xfab000),
            (0x4002c008, 120),
            (0x4002c00c, 0x65000),
            (0x4002c004, 4),
            (0x40008054, 1 << 11),
            (REGS.start + 0x74, 1),
            (REGS.start + 0x40, if i == 0 { 3 } else { 1 }),
            (REGS.start + 0x4c, if i == 0 { 0x8e00 } else { 1 << 16 }),
        ] {
            assert!(bus.write32(a, v));
        }
    }
    let [host, device] = boards;
    let mut pair = Pair::new(host, device).unwrap();
    pair.step_one().unwrap();
    pair.host.bus_event(mimop::usb::BusEvent::Reset).unwrap();
    pair.run_until(1_250_100).unwrap();
    assert_ne!(
        pair.port
            .device
            .make_dma_bus()
            .read32(REGS.start + 0x50)
            .unwrap()
            & (1 << 19),
        0
    );
    let mut bus = pair.host.make_dma_bus();
    assert!(bus.write32(DPRAM.start, 0x1000680));
    assert!(bus.write32(REGS.start + 0x4c, 0x8e03));
    use mimop::state::SaveState;
    pair.run_until(1_250_300).unwrap();
    let mut h = Rp2040System::new();
    let mut d = Rp2040System::new();
    h.restore_state(&pair.host.save_state().unwrap()).unwrap();
    d.restore_state(&pair.port.device.save_state().unwrap())
        .unwrap();
    let mut restored = Pair::resume(h, d).unwrap();
    pair.run_until(1_252_500).unwrap();
    restored.run_until(1_252_500).unwrap();
    assert_eq!(
        pair.host.save_state().unwrap(),
        restored.host.save_state().unwrap()
    );
    assert_eq!(
        pair.port.device.save_state().unwrap(),
        restored.port.device.save_state().unwrap()
    );
    assert_eq!(
        pair.port.device.periph.usb.word(DPRAM.start),
        Some(0x1000680)
    );
    assert_ne!(
        pair.host.make_dma_bus().read32(REGS.start + 0x50).unwrap() & 1 << 18,
        0
    );
}

impl mimop_rp_common::usb::Participant<125> for Rp2040System {
    fn link(&mut self) -> &mut mimop_rp_common::usb::Link<125> {
        &mut self.periph.usb
    }
    fn schedule_link(&mut self) {
        self.periph.schedule_usb(self.current_tick.0);
    }
    fn time(&self) -> u64 {
        Rp2040System::time(self).0
    }
    fn cycles(&self) -> u64 {
        self.current_tick.0
    }
    fn step_tick(&mut self) {
        self.step_one();
    }
}

impl Rp2040System {
    /// Starts the chip with BOOTSEL held and copies a UF2 file to the USB drive of the boot ROM
    /// (§2.8.5.1). The ROM restarts into the new firmware after the last block.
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
}

/// Bus of the exception frames. The boot ROM keeps its stack in the USB RAM during USB boot
/// (RP2040 §2.8.4.1).
pub(super) struct FrameBus<'a> {
    pub memory: &'a mut ArbitratedBus,
    pub usb: &'a mut Link,
}

impl BusAccessor<MasterId> for FrameBus<'_> {
    fn read8(&mut self, ctx: &MasterId, address: u32) -> Result<u8, BusError> {
        self.memory.read8(ctx, address)
    }
    fn read16(&mut self, ctx: &MasterId, address: u32) -> Result<u16, BusError> {
        self.memory.read16(ctx, address)
    }
    fn read32(&mut self, ctx: &MasterId, address: u32) -> Result<u32, BusError> {
        if DPRAM.contains(&address) {
            return self.usb.word(address).ok_or(BusError::Unmapped { address });
        }
        self.memory.read32(ctx, address)
    }
    fn write8(&mut self, ctx: &MasterId, address: u32, value: u8) -> Result<(), BusError> {
        self.memory.write8(ctx, address, value)
    }
    fn write16(&mut self, ctx: &MasterId, address: u32, value: u16) -> Result<(), BusError> {
        self.memory.write16(ctx, address, value)
    }
    fn write32(&mut self, ctx: &MasterId, address: u32, value: u32) -> Result<(), BusError> {
        if DPRAM.contains(&address) {
            return self
                .usb
                .write_word(address, value)
                .then_some(())
                .ok_or(BusError::Unmapped { address });
        }
        self.memory.write32(ctx, address, value)
    }
}
