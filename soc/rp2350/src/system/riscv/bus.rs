//! Hazard3 bus policy. SystemBus owns the peripheral and monitor side effects.
use super::*;
use std::cell::Cell;

pub(super) struct HartBus<'a> {
    pub(super) inner: SystemBus<'a>,
    pub(super) fetch: Priv,
    pub(super) data: Priv,
    pub(super) unsupported: Cell<Option<(u32, &'static str)>>,
}

// ACCESSCTRL offsets, §10.6.3. SRAM0–7 are striped on bits 3:2.
pub(in crate::system) fn permission_register(address: u32) -> Option<u32> {
    Some(match address {
        0x1000_0000..=0x1fff_ffff => 0x18,
        0x2000_0000..=0x2007_ffff => 0x1c + ((address >> 14) & 16) + (address & 12),
        0x2008_0000..=0x2008_0fff => 0x3c,
        0x2008_1000..=0x2008_1fff => 0x40,
        _ => match address & 0xffff_8000 {
            0x4000_0000 => 0x60,                             // SYSINFO
            0x4000_8000 => 0xbc,                             // SYSCFG
            0x4001_0000 => 0xc0,                             // CLOCKS
            0x4001_8000 => 0xdc,                             // PSM
            0x4002_0000 => 0x64,                             // RESETS
            0x4002_8000 => 0x68,                             // IO_BANK0
            0x4003_0000 => 0x6c,                             // IO_QSPI
            0x4003_8000 => 0x70,                             // PADS_BANK0
            0x4004_0000 => 0x74,                             // PADS_QSPI
            0x4004_8000 => 0xc4,                             // XOSC
            0x4005_0000 => 0xcc,                             // PLL_SYS
            0x4005_8000 => 0xd0,                             // PLL_USB
            0x4006_8000 => 0x78,                             // BUSCTRL
            0x4007_0000 => 0xa0,                             // UART0
            0x4007_8000 => 0xa4,                             // UART1
            0x4008_0000 => 0x90,                             // SPI0
            0x4008_8000 => 0x94,                             // SPI1
            0x4009_0000 => 0x84,                             // I2C0
            0x4009_8000 => 0x88,                             // I2C1
            0x400a_0000 => 0x7c,                             // ADC
            0x400a_8000 => 0x8c,                             // PWM
            0x400b_0000 => 0x98,                             // TIMER0
            0x400b_8000 => 0x9c,                             // TIMER1
            0x400c_0000 | 0x5060_0000 => 0x80,               // HSTX
            0x400c_8000 => 0xe0,                             // XIP_CTRL
            0x400d_0000 => 0xe4,                             // XIP_QMI
            0x400d_8000 => 0xd8,                             // WATCHDOG
            0x400e_8000 => 0xc8,                             // ROSC
            0x400f_0000 => 0xb4,                             // TRNG
            0x400f_8000 => 0xb8,                             // SHA256
            0x4010_0000 => 0xb0,                             // POWMAN
            0x4010_8000 => 0xd4,                             // TICKS
            0x4012_0000 | 0x4013_0000 | 0x4013_8000 => 0xa8, // OTP
            0x4014_0000 | 0x4014_8000 => 0x5c,               // CORESIGHT_PERIPH
            0x4016_0000 => 0xac,                             // TBMAN
            0x5000_0000 => 0x44,                             // DMA
            0x5010_0000 | 0x5011_0000 => 0x48,               // USBCTRL
            0x5020_0000 => 0x4c,                             // PIO0
            0x5030_0000 => 0x50,                             // PIO1
            0x5040_0000 => 0x54,                             // PIO2
            0x5050_0000 => 0xe8,                             // XIP_AUX
            0x5070_0000 => 0x58,                             // CORESIGHT_TRACE
            _ => return None,
        },
    })
}

/// Blocks without a register in ACCESSCTRL that only Secure accesses reach: the boot RAM
/// (§10.6.2.3) and the glitch detector (§10.9).
pub(in crate::system) fn always_secure(address: u32) -> bool {
    matches!(address & 0xffff_8000, 0x400e_0000 | 0x4015_8000)
}

impl HartBus<'_> {
    // §10.6.2. M-mode is Secure Privileged, U-mode is Non-secure Unprivileged.
    fn non_secure(&self, privilege: Priv) -> bool {
        let access = &self.inner.periph.sysctrl.rom.accessctrl;
        privilege == Priv::User || access.forces_non_secure(self.inner.local.core_id)
    }
    fn allowed(&self, off: u32, privilege: Priv) -> bool {
        self.inner.periph.sysctrl.rom.accessctrl.core_allowed(
            off,
            self.inner.local.core_id,
            privilege == Priv::Machine,
            self.non_secure(privilege),
        )
    }

    fn attribute_access(&mut self) {
        if self.non_secure(self.data) {
            self.inner.effects.nonsecure = true;
        }
    }

    /// Returns whether the accepted access needs the Non-secure XIP view.
    fn check(&self, address: u32, privilege: Priv, write: bool) -> Result<bool, BusError> {
        let denied = BusError::AccessViolation { address };
        if address >> 28 == 1 {
            if !self.allowed(0x18, privilege) {
                return Err(denied);
            }
            return Ok(self.non_secure(privilege));
        }
        // No other rule applies to SRAM, which takes most accesses.
        if address >> 28 == 2 {
            let access = &self.inner.periph.sysctrl.rom.accessctrl;
            if privilege == Priv::Machine && access.memories_open() {
                return Ok(false);
            }
            return match permission_register(address) {
                Some(off) if !self.allowed(off, privilege) => Err(denied),
                _ => Ok(false),
            };
        }
        let reason = match address & !3 {
            0..=0x7fff if self.inner.periph.sysctrl.rom.rom_boot => None,
            0x10 | 0x7df8 | 0x7d20 | 0x7d24 if !write => None,
            0..=0x7fff => Some("ROM boot and ROM functions"),
            0xd002_0000..=0xd002_0fff if privilege == Priv::User => return Err(denied),
            0xe000_0000..=0xefff_ffff => return Err(denied),
            0x4006_0000..=0x4006_7fff if privilege == Priv::User && write => return Err(denied),
            0x4010_0000..=0x4010_7fff
                if privilege == Priv::User
                    && !self
                        .inner
                        .periph
                        .sysctrl
                        .rom
                        .powman
                        .ns_allowed(io_address(address), write) =>
            {
                return Err(denied);
            }
            _ if always_secure(address) && self.non_secure(privilege) => return Err(denied),
            _ => None,
        };
        if let Some(reason) = reason {
            self.unsupported.set(Some((address, reason)));
            return Err(denied);
        }
        if let Some(off) = permission_register(address)
            && !self.allowed(off, privilege)
        {
            return Err(denied);
        }
        Ok(false)
    }
}

impl BusAccessor<()> for HartBus<'_> {
    fn probe(
        &self,
        ctx: &(),
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if self.check(address, self.data, kind == BusAccessKind::Write)?
            && let Some(q) = &self.inner.periph.qmi
        {
            return SystemBus::<CoreBusBinding>::probe_xip(
                q,
                self.inner.bus,
                address,
                width,
                kind,
                true,
            );
        }
        self.inner.probe(ctx, address, width, kind)
    }
    // Keep permission and mapping resolution on instruction slot refills.
    #[inline(never)]
    fn fetch16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
        // Flash and SRAM without restrictions, the source of most instructions.
        if matches!(address >> 28, 1 | 2)
            && self.fetch == Priv::Machine
            && self.inner.periph.sysctrl.rom.accessctrl.memories_open()
            && let Some(value) = self.inner.bus.read16_memory(address)
        {
            return Ok(value);
        }
        let rom = self.inner.periph.sysctrl.rom.rom_boot;
        if !rom
            && self.fetch == Priv::Machine
            && let Some(insn) = bootrom::hazard3::fetch(address)
        {
            return Ok(insn);
        }
        if self.check(address, self.fetch, false)? {
            return self
                .inner
                .nonsecure_xip::<2>(address, self.inner.local.core_id, None)
                .map(|v| v as u16);
        }
        if let Some(value) = self.inner.bus.read16_memory(address)
            && (rom || address >= 0x1000_0000)
        {
            return Ok(value);
        }
        if !self.inner.bus.xip().contains(address)
            && !self.inner.bus.sram().contains(address)
            && !self
                .inner
                .periph
                .qmi
                .as_ref()
                .is_some_and(|q| q.probe_xip(self.inner.bus, address, 2, false, false))
        {
            return Err(BusError::AccessViolation { address });
        }
        self.inner.fetch16(ctx, address)
    }
    fn read8(&mut self, ctx: &(), address: u32) -> Result<u8, BusError> {
        if self.check(address, self.data, false)? {
            return self
                .inner
                .nonsecure_xip::<1>(address, self.inner.local.core_id, None)
                .map(|v| v as u8);
        }
        self.attribute_access();
        self.inner.read8(ctx, address)
    }
    fn write8(&mut self, ctx: &(), address: u32, value: u8) -> Result<(), BusError> {
        if self.check(address, self.data, true)? {
            return self
                .inner
                .nonsecure_xip::<1>(address, self.inner.local.core_id, Some(u32::from(value)))
                .map(|_| ());
        }
        self.attribute_access();
        self.inner.write8(ctx, address, value)
    }
    fn read16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
        if self.check(address, self.data, false)? {
            return self
                .inner
                .nonsecure_xip::<2>(address, self.inner.local.core_id, None)
                .map(|v| v as u16);
        }
        self.attribute_access();
        self.inner.read16(ctx, address)
    }
    fn write16(&mut self, ctx: &(), address: u32, value: u16) -> Result<(), BusError> {
        if self.check(address, self.data, true)? {
            return self
                .inner
                .nonsecure_xip::<2>(address, self.inner.local.core_id, Some(u32::from(value)))
                .map(|_| ());
        }
        self.attribute_access();
        self.inner.write16(ctx, address, value)
    }
    fn read32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
        if self.check(address, self.data, false)? {
            return self
                .inner
                .nonsecure_xip::<4>(address, self.inner.local.core_id, None);
        }
        self.attribute_access();
        self.inner.read32(ctx, address)
    }
    fn write32(&mut self, ctx: &(), address: u32, value: u32) -> Result<(), BusError> {
        if self.check(address, self.data, true)? {
            return self
                .inner
                .nonsecure_xip::<4>(address, self.inner.local.core_id, Some(value))
                .map(|_| ());
        }
        self.attribute_access();
        self.inner.write32(ctx, address, value)
    }
    fn read_exclusive_status(
        &mut self,
        ctx: &(),
        address: u32,
        width: AccessWidth,
    ) -> Result<(u32, bool), BusError> {
        self.check(address, self.data, false)?;
        let value = self.inner.read_exclusive(ctx, address, width)?;
        Ok((value, crate::exclusive::supports_exclusive(address)))
    }
    fn write_exclusive(
        &mut self,
        ctx: &(),
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<bool, BusError> {
        self.check(address, self.data, true)?;
        self.inner.write_exclusive(ctx, address, width, value)
    }
}

impl HartBus<'_> {
    pub(super) fn poll_word(&mut self, addr: u32, now: u64) -> Option<(u32, Option<u64>)> {
        let p = &self.inner.periph;
        let change = match addr {
            0x400b_0028 | 0x400b_000c | 0x400b_8028 | 0x400b_800c => {
                // These window-local reads already have a decoded timer and offset.
                if !self.allowed(permission_register(addr)?, self.data) {
                    return None;
                }
                let index = ((addr >> 15) & 1) as usize;
                self.inner.tick = Tick(now);
                let (value, change) = self
                    .inner
                    .periph
                    .timer_for_read(index)
                    .read_until(Tick(now), addr & 0xfff)?;
                return Some((value, Some(change)));
            }
            0xd000_01b0 => {
                let change = p.sio.interrupts.next_increment(now);
                self.inner.tick = Tick(now);
                return Some((self.read32(&(), addr).ok()?, change));
            }
            0x4004_8004 => {
                let stable = p.sysctrl.sys_clock.tick(p.sysctrl.xosc.stable_at()?);
                (stable > now).then_some(stable)?
            }
            0xd000_0050 => u64::MAX,
            0x4007_0018 | 0x4007_8018 if !p.sysctrl.uart_clock_refresh_due(now) => {
                let stable = p.sysctrl.xosc.stable_at();
                p.sysctrl.sys_clock.tick(stable.unwrap_or(u64::MAX))
            }
            _ if pio_poll_value(p, addr, 4).is_some() => u64::MAX,
            _ => return None,
        };
        // Poll candidates are aligned peripheral words. They never need an XIP lookup.
        self.check(addr, self.data, false).ok()?;
        self.inner.effects.nonsecure = self.non_secure(self.data);
        self.inner.tick = Tick(now);
        let value = match addr {
            0x400b_0028 | 0x400b_000c if self.inner.periph.sysctrl.ticks.running(2) => {
                self.inner.periph.timer0.read(Tick(now), addr & 0xfff)
            }
            0x400b_8028 | 0x400b_800c if self.inner.periph.sysctrl.ticks.running(3) => {
                self.inner.periph.timer1.read(Tick(now), addr & 0xfff)
            }
            _ => self.inner.route_read32(&(), addr)?,
        };
        Some((value, Some(change)))
    }
}
