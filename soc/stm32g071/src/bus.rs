//! STM32G071 memory and strict MMIO routing (RM0444 memory map).
use crate::{
    exti::Exti,
    gpio::{GpioPort, PortId},
    memory_map as m,
    rcc::{self, Rcc},
    usart::{Usart, UsartId},
};
use essiun_core::{
    bus::{AccessWidth, BusAccessKind, BusAccessor, BusError},
    time::Tick,
};
use essiun_st_ip::serial::TxFrame;
use essiun_st_ip::{
    dma_channel::{self, ChannelDma, ChannelDmaPort, DmaPortError, DmaStart},
    dmamux::Dmamux,
};

#[derive(Clone, Copy)]
enum Target {
    Flash(usize),
    Sram(usize),
    Rcc(u32),
    Gpio(usize, u32),
    Usart(usize, u32),
    Dma(u32),
    Dmamux(u32),
    FlashIf(u32),
    Pwr(u32),
    Syscfg(u32),
    Dbg(u32),
    Exti(u32),
    Unimplemented(&'static str),
}

pub struct Stm32g071Bus {
    flash: Vec<u8>,
    sram: Vec<u8>,
    pub rcc: Rcc,
    pub gpio: [GpioPort; 5],
    pub usart: [Usart; 3],
    pub dma: ChannelDma<7>,
    pub dmamux: Dmamux<7, 4>,
    pub exti: Exti,
    pin_tx: [[Vec<TxFrame>; 16]; 5],
    flash_if: [u32; 33],
    flash_key_phase: u8,
    flash_key_failed: bool,
    pwr: [u32; 20],
    syscfg: u32,
    syscfg2: u32,
    dbgmcu: [u32; 4],
    halt: Option<String>,
    tick: Tick,
    dma_last_tick: u64,
    code_epoch: u64,
}
impl Stm32g071Bus {
    pub const fn syscfg_writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x01ff_07fb,
            0x18 => 0x10b,
            _ => 0,
        }
    }
    pub const fn dbg_writable_mask(offset: u32) -> u32 {
        match offset {
            4 => 6,
            8 => 0xc020_1c33,
            12 => 0x0007_8800,
            _ => 0,
        }
    }
    pub const fn flash_writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x0005_0b07,
            8 | 12 => u32::MAX,
            0x10 => 0x0005_c3fb,
            0x14 => 0xff07_bfff,
            0x18 | 0x1c => 0xc100_0000,
            0x20 => 0x3f4f_ffff,
            _ => 0,
        }
    }
    fn fresh_flash_if() -> [u32; 33] {
        let mut regs = [0; 33];
        regs[0] = 0x600;
        regs[5] = 0xc000_0000;
        regs[8..=14].fill(0xf000_0000);
        regs[32] = 0xf000_0000;
        regs
    }
    /// PWR field masks from the STM32G071 SVD.
    pub const fn pwr_writable_mask(offset: u32) -> u32 {
        match offset {
            0 => 0x473f,
            4 => 0x7f,
            8 => 0x873b,
            12 => 0x33b,
            0x18 => 0x13b,
            0x20..=0x34 if offset & 3 == 0 => 0xffff,
            0x38 | 0x3c => 0x37f,
            0x40 | 0x44 => 0xffff,
            0x48 | 0x4c => 7,
            _ => 0,
        }
    }
    pub fn new(hse_hz: Option<u32>) -> Self {
        let flash_if = Self::fresh_flash_if();
        let mut pwr = [0; 20];
        pwr[0] = 0x200;
        pwr[2] = 0x8000;
        Self {
            flash: vec![0xff; m::FLASH_SIZE],
            sram: vec![0; m::SRAM_SIZE],
            rcc: Rcc::new(hse_hz),
            gpio: PortId::ALL.map(GpioPort::new),
            usart: UsartId::ALL.map(Usart::new),
            dma: ChannelDma::new(),
            dmamux: Dmamux::new(),
            exti: Exti::new(),
            pin_tx: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            flash_if,
            flash_key_phase: 0,
            flash_key_failed: false,
            pwr,
            syscfg: 0,
            syscfg2: 0,
            dbgmcu: [0x460, 0, 0, 0],
            halt: None,
            tick: Tick(0),
            dma_last_tick: 0,
            code_epoch: 0,
        }
    }
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash[offset..offset + bytes.len()].copy_from_slice(bytes);
        self.code_epoch = self.code_epoch.wrapping_add(1);
    }
    pub fn load_sram(&mut self, offset: usize, bytes: &[u8]) {
        self.sram[offset..offset + bytes.len()].copy_from_slice(bytes);
        self.code_epoch = self.code_epoch.wrapping_add(1);
    }
    pub(crate) fn code_epoch(&self) -> u64 {
        self.code_epoch
    }
    /// SRAM and externally driven wires survive SYSRESETREQ (RM0444 reset domain).
    pub(crate) fn rebuilt_for_reset(&mut self, hse_hz: Option<u32>, now: Tick) -> Self {
        let mut fresh = Self::new(hse_hz);
        fresh.flash = std::mem::take(&mut self.flash);
        fresh.sram = std::mem::take(&mut self.sram);
        fresh.pin_tx = std::mem::take(&mut self.pin_tx);
        for port in PortId::ALL {
            for (pin, level) in self.gpio[port.index()]
                .external_inputs()
                .into_iter()
                .enumerate()
            {
                fresh.gpio[port.index()].set_external(pin, level);
            }
        }
        for id in UsartId::ALL {
            fresh.usart[id.index()].inherit_wire_input(&mut self.usart[id.index()]);
        }
        fresh.tick = now;
        fresh.dma_last_tick = now.0;
        fresh.code_epoch = self.code_epoch.wrapping_add(1);
        fresh
            .exti
            .set_previous(fresh.gpio.each_ref().map(GpioPort::pad_levels));
        fresh
    }
    pub fn set_external(&mut self, port: PortId, pin: usize, level: Option<bool>) {
        self.gpio[port.index()].set_external(pin, level);
        self.sample_exti_edges();
    }
    pub fn sample_exti_edges(&mut self) {
        self.exti
            .sample(self.gpio.each_ref().map(GpioPort::pad_levels));
    }
    pub fn exti_irq_lines(&self) -> [bool; 3] {
        self.exti.irq_lines()
    }
    pub fn take_exti_event(&mut self) -> bool {
        self.exti.take_event()
    }
    fn routed_rx(&self, port: PortId, pin: usize) -> Option<usize> {
        let (index, af) = match (port, pin) {
            (PortId::A, 10) => (0, 1),
            (PortId::B, 7) => (0, 0),
            (PortId::A, 3) => {
                let afr = self.gpio[0].config(0x20);
                match (afr >> 12) & 15 {
                    1 => (1, 1),
                    6 => (2, 6),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let gpio = &self.gpio[port.index()];
        let afr = gpio.config(if pin < 8 { 0x20 } else { 0x24 });
        ((gpio.config(0) >> (pin * 2)) & 3 == 2 && (afr >> ((pin % 8) * 4)) & 15 == af)
            .then_some(index)
    }
    pub fn inject_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, now: Tick) -> bool {
        let Some(i) = self.routed_rx(port, pin) else {
            return false;
        };
        self.usart[i].inject_rx(data, now);
        true
    }
    pub fn push_rx_on_pin(&mut self, port: PortId, pin: usize, data: u16, at: Tick) -> bool {
        let Some(i) = self.routed_rx(port, pin) else {
            return false;
        };
        self.usart[i].push_rx(data, at)
    }
    pub fn push_rx_error_on_pin(
        &mut self,
        port: PortId,
        pin: usize,
        data: u16,
        error: essiun_core::fault::UartLineError,
        at: Tick,
    ) -> bool {
        let Some(i) = self.routed_rx(port, pin) else {
            return false;
        };
        self.usart[i].push_rx_error(data, error, at)
    }
    pub fn halt_reason(&self) -> Option<&str> {
        self.halt.as_deref()
    }
    pub fn take_halt_reason(&mut self) -> Option<String> {
        self.halt.take()
    }
    pub fn current_tick(&self) -> Tick {
        self.tick
    }
    pub fn set_tick(&mut self, now: Tick) {
        self.tick = now;
        for u in &mut self.usart {
            u.sync(now);
        }
        self.route_tx();
        if now.0 > self.dma_last_tick {
            self.dma_last_tick = now.0;
            dma_channel::service(self, 0)
        }
    }
    fn route_tx(&mut self) {
        for i in 0..3 {
            let route = match i {
                0 => &[(0, 9, 1), (1, 6, 0)][..],
                1 => &[(0, 2, 1)][..],
                _ => &[(0, 2, 6)][..],
            };
            for f in self.usart[i].take_tx() {
                for &(port, pin, af) in route {
                    let moder = self.gpio[port].config(0);
                    let afr = self.gpio[port].config(if pin < 8 { 0x20 } else { 0x24 });
                    if (moder >> (pin * 2)) & 3 == 2 && (afr >> ((pin % 8) * 4)) & 15 == af {
                        self.pin_tx[port][pin as usize].push(f)
                    }
                }
            }
        }
    }
    pub fn take_tx_on_pin(&mut self, port: PortId, pin: usize) -> Vec<TxFrame> {
        if pin >= 16 {
            return Vec::new();
        }
        std::mem::take(&mut self.pin_tx[port.index()][pin])
    }
    pub fn hclk_hz(&self) -> u32 {
        self.rcc.hclk_hz()
    }
    pub fn pclk_hz(&self) -> u32 {
        self.rcc.pclk_hz()
    }
    pub fn next_event(&self) -> Option<Tick> {
        let dma_due = self.rcc.gate(rcc::reg::AHBENR, 0)
            && (0..7).any(|i| {
                let ccr = self.dma.read(8 + i * 20);
                ccr & 1 != 0 && (ccr & (1 << 14) != 0 || self.request(0, i as usize))
            });
        let dma_due = dma_due.then_some(Tick(self.tick.0 + 1));
        self.usart
            .iter()
            .filter_map(Usart::next_event)
            .chain(dma_due)
            .min()
    }
    pub fn snapshot_bytes(&self) -> (Vec<u8>, Vec<u8>) {
        (self.flash.clone(), self.sram.clone())
    }
    pub fn snapshot_peripherals(&self) -> (Vec<u32>, Vec<u32>, Vec<TxFrame>) {
        let dma = (0..=0x90).step_by(4).map(|o| self.dma.read(o)).collect();
        let dmamux = (0..=0x144)
            .step_by(4)
            .map(|o| self.dmamux.read(o))
            .collect();
        let frames = self
            .pin_tx
            .iter()
            .flat_map(|pins| pins.iter().flat_map(|v| v.iter().copied()))
            .collect();
        (dma, dmamux, frames)
    }
    pub fn snapshot_state(&self) -> String {
        format!(
            "gpio={:?};usart={:?};dma={:?};dmamux={:?};exti={:?};flash_if={:?};pwr={:?};syscfg={};syscfg2={};dbgmcu={:?};pin_tx={:?};key_phase={};key_failed={};dma_last_tick={}",
            self.gpio,
            self.usart,
            self.dma,
            self.dmamux,
            self.exti,
            self.flash_if,
            self.pwr,
            self.syscfg,
            self.syscfg2,
            self.dbgmcu,
            self.pin_tx,
            self.flash_key_phase,
            self.flash_key_failed,
            self.dma_last_tick
        )
    }
    pub fn irq_lines(&self) -> [bool; 3] {
        self.usart.each_ref().map(Usart::irq_line)
    }
    fn decode(address: u32, size: usize) -> Option<Target> {
        let range = |base: u32, len: u32| {
            address
                .checked_sub(base)
                .filter(|&o| o < len && (o as usize) + size <= len as usize)
        };
        if let Some(o) =
            range(0, m::FLASH_SIZE as u32).or_else(|| range(m::FLASH_BASE, m::FLASH_SIZE as u32))
        {
            return Some(Target::Flash(o as usize));
        }
        if let Some(o) = range(m::SRAM_BASE, m::SRAM_SIZE as u32) {
            return Some(Target::Sram(o as usize));
        }
        if let Some(o) = range(m::RCC_BASE, 0x64) {
            return Some(Target::Rcc(o));
        }
        if let Some(o) = range(m::EXTI_BASE, 0x400) {
            return Some(Target::Exti(o));
        }
        if let Some(o) = range(m::DMA1_BASE, 0x94) {
            return Some(Target::Dma(o));
        }
        if let Some(o) = range(m::DMAMUX_BASE, 0x400) {
            return Some(Target::Dmamux(o));
        }
        for (i, p) in PortId::ALL.iter().copied().enumerate() {
            if let Some(o) = range(p.base(), 0x2c) {
                return Some(Target::Gpio(i, o));
            }
        }
        for (i, u) in UsartId::ALL.iter().copied().enumerate() {
            if let Some(o) = range(u.base(), 0x30) {
                return Some(Target::Usart(i, o));
            }
        }
        if let Some(o) = range(m::FLASH_IF_BASE, 0x84) {
            return Some(Target::FlashIf(o));
        }
        if let Some(o) = range(m::PWR_BASE, 0x50) {
            return Some(Target::Pwr(o));
        }
        if let Some(o) = range(m::SYSCFG_BASE, 0x100) {
            if (0x30..0x34).contains(&o) {
                return Some(Target::Unimplemented("VREFBUF"));
            }
            return Some(Target::Syscfg(o));
        }
        if let Some(o) = range(m::DBGMCU_BASE, 0x10) {
            return Some(Target::Dbg(o));
        }
        for &(name, base) in m::UNIMPLEMENTED {
            if range(base, 0x400).is_some() {
                return Some(Target::Unimplemented(name));
            }
        }
        None
    }
    fn check(address: u32, size: usize, kind: BusAccessKind) -> Result<Target, BusError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        if !address.is_multiple_of(size as u32) {
            return Err(BusError::Alignment { address, width });
        }
        let t = Self::decode(address, size).ok_or(BusError::Unmapped { address })?;
        if matches!(t, Target::Flash(_)) && matches!(kind, BusAccessKind::Write) {
            return Ok(t);
        }
        Ok(t)
    }
    fn read_access(&mut self, address: u32, size: usize) -> Result<u32, BusError> {
        let target = Self::check(address, size, BusAccessKind::Read)?;
        let (word, shift) = match target {
            Target::Flash(o) => return Ok(read_bytes(&self.flash, o, size)),
            Target::Sram(o) => return Ok(read_bytes(&self.sram, o, size)),
            Target::Rcc(o) => (self.rcc.read(o & !3), (o & 3) * 8),
            Target::Exti(o) => (self.exti.read(o & !3), (o & 3) * 8),
            Target::Gpio(i, o) => {
                let p = PortId::ALL[i];
                let v = if self
                    .rcc
                    .gate(rcc::reg::IOPENR, p.index() as u8 + u8::from(p == PortId::F))
                {
                    self.gpio[i].read_lanes(o & !3, lane_mask(o, size))
                } else {
                    0
                };
                (v, (o & 3) * 8)
            }
            Target::Usart(i, o) => {
                let u = UsartId::ALL[i];
                let (gate, bit) = u.gate();
                let v = if self.rcc.gate(gate, bit) {
                    self.usart[i].read(o & !3, self.tick)
                } else {
                    0
                };
                (v, (o & 3) * 8)
            }
            Target::Dma(o) => (
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dma.read(o & !3)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Dmamux(o) => (
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dmamux.read(o & !3)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::FlashIf(o) => (
                self.flash_if.get((o / 4) as usize).copied().unwrap_or(0),
                (o & 3) * 8,
            ),
            Target::Pwr(o) => (
                if self.rcc.gate(rcc::reg::APBENR1, 28) {
                    self.pwr.get((o / 4) as usize).copied().unwrap_or(0)
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Syscfg(o) => (
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    if o & !3 == 0 {
                        self.syscfg
                    } else if o & !3 == 0x18 {
                        self.syscfg2
                    } else {
                        0
                    }
                } else {
                    0
                },
                (o & 3) * 8,
            ),
            Target::Dbg(o) => (self.dbgmcu[(o / 4) as usize], (o & 3) * 8),
            Target::Unimplemented(name) => {
                self.halt = Some(format!("unimplemented STM32G071 peripheral {name}"));
                return Ok(0);
            }
        };
        Ok((word >> shift) & low_mask(size))
    }
    fn write_access(&mut self, address: u32, size: usize, value: u32) -> Result<(), BusError> {
        let target = Self::check(address, size, BusAccessKind::Write)?;
        let lanes = lane_mask(address, size);
        let shifted = value << ((address & 3) * 8);
        match target {
            Target::Flash(_) => self.flash_if[4] |= 1 << 7,
            Target::Sram(o) => {
                self.sram[o..o + size].copy_from_slice(&value.to_le_bytes()[..size]);
                self.code_epoch = self.code_epoch.wrapping_add(1);
            }
            Target::Exti(o) => self.exti.write(o & !3, shifted, lanes),
            Target::Rcc(o) => {
                let old = self.rcc.read(o & !3);
                self.rcc.write(o & !3, shifted, lanes);
                if matches!(
                    o & !3,
                    rcc::reg::IOPRSTR | rcc::reg::AHBRSTR | rcc::reg::APBRSTR1 | rcc::reg::APBRSTR2
                ) {
                    let new = self.rcc.read(o & !3);
                    let asserted = new & !old;
                    if o & !3 == rcc::reg::IOPRSTR {
                        for (i, p) in PortId::ALL.iter().copied().enumerate() {
                            let bit = i + usize::from(p == PortId::F);
                            if asserted & (1 << bit) != 0 {
                                self.gpio[i].reset_registers(p)
                            }
                        }
                    }
                    if o & !3 == rcc::reg::AHBRSTR && asserted & 1 != 0 {
                        self.dma = ChannelDma::new();
                        self.dmamux = Dmamux::new()
                    }
                    if o & !3 == rcc::reg::AHBRSTR && asserted & (1 << 8) != 0 {
                        self.flash_if = Self::fresh_flash_if();
                        self.flash_key_phase = 0;
                        self.flash_key_failed = false;
                    }
                    if o & !3 == rcc::reg::APBRSTR1 {
                        for i in 1..3 {
                            let (g, b) = UsartId::ALL[i].gate();
                            if g == rcc::reg::APBENR1 && asserted & (1 << b) != 0 {
                                self.usart[i].reset()
                            }
                        }
                    }
                    if o & !3 == rcc::reg::APBRSTR2 && asserted & (1 << 14) != 0 {
                        self.usart[0].reset()
                    }
                    if o & !3 == rcc::reg::APBRSTR1 && asserted & (1 << 28) != 0 {
                        self.pwr = [0; 20];
                        self.pwr[0] = 0x200;
                        self.pwr[2] = 0x8000;
                    }
                    if o & !3 == rcc::reg::APBRSTR2 && asserted & 1 != 0 {
                        self.syscfg = 0;
                        self.syscfg2 = 0;
                    }
                }
                if let Some(s) = self.rcc.unsupported() {
                    self.halt = Some(format!("unsupported STM32G071 {s}"))
                }
                if self.rcc.hclk_hz() > 24_000_000 && self.flash_if[0] & 7 == 0
                    || self.rcc.hclk_hz() > 48_000_000 && self.flash_if[0] & 7 < 2
                {
                    self.halt = Some("unsupported STM32G071 FLASH latency for HCLK".into())
                }
                if (self.pwr[0] >> 9) & 3 == 2 && self.rcc.hclk_hz() > 16_000_000 {
                    self.halt = Some("unsupported STM32G071 VOS range for HCLK".into())
                }
                for (i, u) in UsartId::ALL.iter().copied().enumerate() {
                    let (g, b) = u.gate();
                    self.usart[i].set_clock_enabled(self.rcc.gate(g, b), self.tick);
                    self.usart[i]
                        .set_apb_divider(self.rcc.hclk_hz() / self.rcc.pclk_hz(), self.tick);
                }
            }
            Target::Gpio(i, o) => {
                let p = PortId::ALL[i];
                if self
                    .rcc
                    .gate(rcc::reg::IOPENR, p.index() as u8 + u8::from(p == PortId::F))
                {
                    self.gpio[i].write(o & !3, shifted, lanes)
                }
            }
            Target::Usart(i, o) => {
                let u = UsartId::ALL[i];
                let (g, b) = u.gate();
                if self.rcc.gate(g, b) {
                    self.usart[i].write(o & !3, shifted, lanes, self.tick);
                    if let Some(s) = self.usart[i].unsupported() {
                        self.halt = Some(format!("unsupported STM32G071 USART feature {s}"))
                    }
                }
            }
            Target::Dma(o) => {
                if self.rcc.gate(rcc::reg::AHBENR, 0)
                    && let Some(ch) = self.dma.write(o & !3, shifted, lanes)
                {
                    match dma_channel::validate_start(self, 0, ch) {
                        DmaStart::Valid => {}
                        DmaStart::StaleFlags => {
                            self.halt = Some("unsupported STM32G071 DMA stale flags".into())
                        }
                        DmaStart::Unsupported(s) => {
                            self.halt = Some(format!("unsupported STM32G071 {s}"))
                        }
                    };
                    if let Some(id) = self.dmamux.selected_request(ch)
                        && crate::dma_map::usart_request(id).is_none()
                    {
                        self.halt = Some(format!("unsupported STM32G071 DMAMUX request {id}"))
                    }
                }
            }
            Target::Dmamux(o) => {
                if self.rcc.gate(rcc::reg::AHBENR, 0)
                    && let Some(s) = self.dmamux.write(o & !3, shifted, lanes)
                {
                    self.halt = Some(format!("unsupported STM32G071 {s}"))
                }
                if o < 28 {
                    let ch = (o / 4) as usize;
                    if self.dma.read(8 + ch as u32 * 20) & 1 != 0
                        && let Some(id) = self.dmamux.selected_request(ch)
                        && crate::dma_map::usart_request(id).is_none()
                    {
                        self.halt = Some(format!("unsupported STM32G071 DMAMUX request {id}"))
                    }
                }
            }
            Target::FlashIf(o) => {
                if o == 0 {
                    let old = self.flash_if[0];
                    self.flash_if[0] =
                        essiun_st_ip::merge(old, shifted, lanes, Self::flash_writable_mask(0));
                    if self.rcc.hclk_hz() > 24_000_000 && self.flash_if[0] & 7 == 0
                        || self.rcc.hclk_hz() > 48_000_000 && self.flash_if[0] & 7 < 2
                    {
                        self.halt = Some("unsupported STM32G071 FLASH latency for HCLK".into())
                    }
                }
                if o == 8 && lanes == u32::MAX && !self.flash_key_failed {
                    match (self.flash_key_phase, shifted) {
                        (0, 0x4567_0123) => self.flash_key_phase = 1,
                        (1, 0xcdef_89ab) => {
                            self.flash_if[5] &= !(1 << 31);
                            self.flash_key_phase = 0
                        }
                        _ => {
                            self.flash_key_phase = 0;
                            self.flash_key_failed = true
                        }
                    }
                }
                if o == 0x14 && self.flash_if[5] & (1 << 31) == 0 {
                    self.flash_if[5] = essiun_st_ip::merge(
                        self.flash_if[5],
                        shifted,
                        lanes,
                        Self::flash_writable_mask(0x14),
                    );
                    if self.flash_if[5] & 7 != 0 {
                        self.halt = Some("unsupported STM32G071 FLASH programming".into())
                    }
                }
            }
            Target::Pwr(o) => {
                if self.rcc.gate(rcc::reg::APBENR1, 28) && (o / 4) < 20 {
                    let idx = (o / 4) as usize;
                    self.pwr[idx] = essiun_st_ip::merge(
                        self.pwr[idx],
                        shifted,
                        lanes,
                        Self::pwr_writable_mask(o & !3),
                    );
                    if o == 0 && (self.pwr[0] >> 9) & 3 == 2 && self.rcc.hclk_hz() > 16_000_000 {
                        self.halt = Some("unsupported STM32G071 VOS range for HCLK".into())
                    }
                }
            }
            Target::Syscfg(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    if o & !3 == 0 {
                        self.syscfg = essiun_st_ip::merge(
                            self.syscfg,
                            shifted,
                            lanes,
                            Self::syscfg_writable_mask(0),
                        );
                        if self.syscfg & 3 != 0 {
                            self.halt = Some("unsupported STM32G071 SYSCFG memory remap".into());
                        }
                    } else if o & !3 == 0x18 {
                        self.syscfg2 = essiun_st_ip::merge(
                            self.syscfg2,
                            shifted,
                            lanes,
                            Self::syscfg_writable_mask(0x18),
                        );
                    }
                }
            }
            Target::Dbg(o) => {
                let i = (o / 4) as usize;
                self.dbgmcu[i] = essiun_st_ip::merge(
                    self.dbgmcu[i],
                    shifted,
                    lanes,
                    Self::dbg_writable_mask(o & !3),
                );
            }
            Target::Unimplemented(name) => {
                self.halt = Some(format!("unimplemented STM32G071 peripheral {name}"))
            }
        }
        Ok(())
    }
    pub fn peek(&self, address: u32, size: usize) -> Option<u32> {
        if !matches!(size, 1 | 2 | 4) {
            return None;
        }
        let target = Self::check(address, size, BusAccessKind::Read).ok()?;
        let word = match target {
            Target::Flash(o) => return Some(read_bytes(&self.flash, o, size)),
            Target::Sram(o) => return Some(read_bytes(&self.sram, o, size)),
            Target::Rcc(o) => self.rcc.read(o & !3),
            Target::Exti(o) => self.exti.read(o & !3),
            Target::Gpio(i, o) => {
                let p = PortId::ALL[i];
                if !self
                    .rcc
                    .gate(rcc::reg::IOPENR, p.index() as u8 + u8::from(p == PortId::F))
                {
                    0
                } else if o & !3 == 0x10 {
                    self.gpio[i].pad_levels() as u32
                } else if matches!(o & !3, 0x18 | 0x28) {
                    0
                } else {
                    self.gpio[i].config(o & !3)
                }
            }
            Target::Usart(i, o) => {
                let (g, b) = UsartId::ALL[i].gate();
                if self.rcc.gate(g, b) {
                    self.usart[i].peek(o & !3).unwrap_or(0)
                } else {
                    0
                }
            }
            Target::Dma(o) => {
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dma.read(o & !3)
                } else {
                    0
                }
            }
            Target::Dmamux(o) => {
                if self.rcc.gate(rcc::reg::AHBENR, 0) {
                    self.dmamux.read(o & !3)
                } else {
                    0
                }
            }
            Target::FlashIf(o) => self.flash_if.get((o / 4) as usize).copied().unwrap_or(0),
            Target::Pwr(o) => {
                if self.rcc.gate(rcc::reg::APBENR1, 28) {
                    self.pwr.get((o / 4) as usize).copied().unwrap_or(0)
                } else {
                    0
                }
            }
            Target::Syscfg(o) => {
                if self.rcc.gate(rcc::reg::APBENR2, 0) {
                    if o & !3 == 0 {
                        self.syscfg
                    } else if o & !3 == 0x18 {
                        self.syscfg2
                    } else {
                        0
                    }
                } else {
                    0
                }
            }
            Target::Dbg(o) => self.dbgmcu[(o / 4) as usize],
            Target::Unimplemented(_) => 0,
        };
        Some((word >> ((address & 3) * 8)) & low_mask(size))
    }
}
fn low_mask(size: usize) -> u32 {
    if size == 4 {
        u32::MAX
    } else {
        (1u32 << (size * 8)) - 1
    }
}
fn lane_mask(address: u32, size: usize) -> u32 {
    low_mask(size) << ((address & 3) * 8)
}
fn read_bytes(bytes: &[u8], o: usize, size: usize) -> u32 {
    let mut b = [0; 4];
    b[..size].copy_from_slice(&bytes[o..o + size]);
    u32::from_le_bytes(b)
}
impl BusAccessor<()> for Stm32g071Bus {
    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Self::check(
            address,
            match width {
                AccessWidth::Byte => 1,
                AccessWidth::HalfWord => 2,
                AccessWidth::Word => 4,
            },
            kind,
        )
        .map(|_| ())
    }
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        self.read_access(address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.read_access(address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        self.read_access(address, 4)
    }
    fn write8(&mut self, _: &(), address: u32, value: u8) -> Result<(), BusError> {
        self.write_access(address, 1, value as u32)
    }
    fn write16(&mut self, _: &(), address: u32, value: u16) -> Result<(), BusError> {
        self.write_access(address, 2, value as u32)
    }
    fn write32(&mut self, _: &(), address: u32, value: u32) -> Result<(), BusError> {
        self.write_access(address, 4, value)
    }
}
impl ChannelDmaPort<7> for Stm32g071Bus {
    fn dma(&self, _: usize) -> &ChannelDma<7> {
        &self.dma
    }
    fn dma_mut(&mut self, _: usize) -> &mut ChannelDma<7> {
        &mut self.dma
    }
    fn controller_clocked(&self, _: usize) -> bool {
        self.rcc.gate(rcc::reg::AHBENR, 0)
    }
    fn request(&self, _: usize, ch: usize) -> bool {
        self.dmamux
            .selected_request(ch)
            .and_then(crate::dma_map::usart_request)
            .is_some_and(|(i, tx)| {
                if tx {
                    self.usart[i].tx_dma_request()
                } else {
                    self.usart[i].rx_dma_request()
                }
            })
    }
    fn read(&mut self, address: u32, width: usize) -> Result<u32, DmaPortError> {
        self.read_access(address, width).map_err(|_| DmaPortError)
    }
    fn write(&mut self, address: u32, width: usize, value: u32) -> Result<(), DmaPortError> {
        self.write_access(address, width, value)
            .map_err(|_| DmaPortError)
    }
    fn dma_irq_dirty(&mut self) {}
    fn transfer_complete(&mut self, _: usize, _: usize) {}
}
