//! RM0433 Rev 9 §2.1 Table 3 pp.104–105, §17.3.1 Table 123 p.696.
//! Serial requests are levels. Timer requests last one DMA pass.
use super::*;
use mimop_stm32_common::ip::dma::{self, Dma, DmaPort, DmaPortError, DmaStart, bit, reg};

pub(crate) const IRQS: [usize; 16] = [
    11, 12, 13, 14, 15, 16, 17, 47, 56, 57, 58, 59, 60, 68, 69, 70,
];
// RM0433 Table 124. Decode before SERIAL, whose D3 entries overlap 9 and 10.
fn adc_unit(request: u8) -> Option<usize> {
    match request {
        9 => Some(0),
        10 => Some(1),
        115 => Some(2),
        _ => None,
    }
}
// RM0433 DMAMUX1 (Rev 9 Tables 124–125), checked against
// stm32-metapac 21 STM32H743ZI. TIM4_CH4 and TIM15_CH2 have no line.
fn timer(request: u8) -> Option<(TimId, u8)> {
    use TimId::*;
    use mimop_stm32_common::ip::tim::dma_request::{CC1, COM, TRIG, UP};
    Some(match request {
        16 => (Tim1, TRIG),
        17 => (Tim1, COM),
        28 => (Tim3, TRIG),
        52 => (Tim8, TRIG),
        53 => (Tim8, COM),
        60 => (Tim5, TRIG),
        107 => (Tim15, TRIG),
        108 => (Tim15, COM),
        11..=14 => (Tim1, 1 << (request - 10)),
        15 => (Tim1, UP),
        18..=21 => (Tim2, 1 << (request - 17)),
        22 => (Tim2, UP),
        23..=26 => (Tim3, 1 << (request - 22)),
        27 => (Tim3, UP),
        29..=31 => (Tim4, 1 << (request - 28)),
        32 => (Tim4, UP),
        47..=50 => (Tim8, 1 << (request - 46)),
        51 => (Tim8, UP),
        55..=58 => (Tim5, 1 << (request - 54)),
        59 => (Tim5, UP),
        69 => (Tim6, UP),
        70 => (Tim7, UP),
        105 => (Tim15, CC1),
        106 => (Tim15, UP),
        109 => (Tim16, CC1),
        110 => (Tim16, UP),
        111 => (Tim17, CC1),
        112 => (Tim17, UP),
        _ => return None,
    })
}
const CHSEL: u32 = 7 << 25;

#[derive(Clone, Copy)]
enum Serial {
    Spi(SpiId),
    I2c(I2cId),
    Usart(UsartId),
}

// RM0433 Tables 124, 125, 128. DMAMUX2 serial IDs are disjoint from
// DMAMUX1 serial IDs, but overlap its timer and generator requests.
const SERIAL: [Option<Serial>; 86] = {
    let mut table = [None; 86];
    let mut i = 0;
    while i < SpiId::ALL.len() {
        let id = SpiId::ALL[i];
        table[id.dma_rx() as usize] = Some(Serial::Spi(id));
        i += 1;
    }
    i = 0;
    while i < I2cId::ALL.len() {
        let id = I2cId::ALL[i];
        table[id.dma_rx() as usize] = Some(Serial::I2c(id));
        i += 1;
    }
    i = 0;
    let usart_rx = [41, 43, 45, 63, 65, 71, 79, 81, 9];
    while i < usart_rx.len() {
        table[usart_rx[i]] = Some(Serial::Usart(UsartId::ALL[i]));
        i += 1;
    }
    table
};
impl Stm32h743Bus {
    pub(crate) fn dma_line(&self, index: usize) -> bool {
        self.controller_clocked(index / 8) && self.dma[index / 8].irq(index % 8)
    }

    // RM0433 Tables 124, 125, 128. Every RX request immediately precedes TX.
    pub(super) fn serial_request(
        &self,
        request: u8,
        tx: bool,
        d3: bool,
        width: usize,
    ) -> Option<(u32, bool)> {
        let sai = match (d3, request) {
            (false, 87 | 88) => Some((0, 0x40015800)),
            (false, 89 | 90) => Some((1, 0x40015c00)),
            (false, 113 | 114) => Some((2, 0x40016000)),
            (true, 15 | 16) => Some((3, 0x58005400)),
            _ => None,
        };
        if let Some((i, a)) = sai {
            let j = usize::from(request.is_multiple_of(2));
            return Some((a + 32 * (1 + j as u32), self.sai_dma(i, j, tx)));
        }
        if matches!(request, 93 | 94) && !d3 && !tx && width == 4 {
            let control = request == 94;
            return Some((
                if control { 0x40004014 } else { 0x40004010 },
                self.spdif().is_some_and(|r| {
                    if control {
                        r.control_dma()
                    } else {
                        r.data_dma()
                    }
                }),
            ));
        }
        let rx = request.checked_sub(u8::from(tx))?;
        if (9..=13).contains(&rx) != d3 {
            return None;
        }
        match SERIAL.get(usize::from(rx)).copied().flatten()? {
            Serial::Spi(id) => {
                let spi = &self.links.spi[id.index()];
                let offset = if tx {
                    crate::spi::reg::TXDR
                } else {
                    crate::spi::reg::RXDR
                };
                let level = self.rcc.link_enabled(id.gate())
                    && if tx {
                        spi.tx_dma_request_for(width)
                    } else {
                        spi.rx_dma_request()
                    };
                Some((id.base() + offset, level))
            }
            Serial::I2c(id) => {
                if width != 1 {
                    return None;
                }
                let i = &self.links.i2c[id.index()];
                let offset = if tx {
                    crate::i2c::reg::TXDR
                } else {
                    crate::i2c::reg::RXDR
                };
                let level = self.rcc.link_enabled(id.gate())
                    && if tx {
                        i.tx_dma_request()
                    } else {
                        i.rx_dma_request()
                    };
                Some((id.base() + offset, level))
            }
            Serial::Usart(id) => {
                let u = self.usart(id);
                let offset = if tx { usart::reg::TDR } else { usart::reg::RDR };
                let level = self.rcc.usart_enabled(id)
                    && if tx {
                        u.tx_enabled() && u.tx_dma_request()
                    } else {
                        u.rx_enabled() && u.rx_dma_request()
                    };
                Some((id.base() + offset, level))
            }
        }
    }
    fn route(&self, c: usize, s: usize, dir: u32) -> Option<(u32, bool)> {
        let request = self.mux.selected_request(8 * c + s)?;
        if (67..=68).contains(&request) && dir == 1 {
            let i = usize::from(request - 67);
            let par = self.dma[c].streams[s].par;
            return mimop_stm32_common::ip::dac::Dma::destination(i, par).then(|| {
                (
                    par,
                    self.rcc.link_enabled(crate::dac::GATE) && self.adc.model.dac().dma.request(i),
                )
            });
        }
        if (101..=104).contains(&request) && dir == 0 {
            let i = usize::from(request - 101);
            let par = self.dma[c].streams[s].par;
            return Some((
                0x40017118 + i as u32 * 128 + (par & 4),
                self.rcc.dfsdm_enabled() && self.adc.model.dfsdm.dma(i, par & 4 != 0),
            ));
        }
        if request <= 8 {
            return Some((0, self.mux.generated(request)));
        }
        if let Some(unit) = adc_unit(request) {
            let stream = &self.dma[c].streams[s];
            if dir != 0 || stream.peripheral_size().is_none() {
                return None;
            }
            let running = self.power == PowerState::Run
                || self.power == PowerState::Sleep
                    && self
                        .rcc
                        .sleep_gate((crate::rcc::registers::AHB1ENR, c as u32));
            // RM0433 §25.4.32 uses DAMDF=10 for both CDR and CDR2.
            if unit == 0 && stream.par == 0x4002_2310 && self.adc.model.cdr2_enabled() {
                if stream.peripheral_size() != Some(4) || stream.cr & bit::CR_PBURST != 0 {
                    return None;
                }
                return Some((stream.par, running && self.adc.model.cdr2_request()));
            }
            let dr = if unit == 0 && self.adc.model.packed() {
                0x4002_230c
            } else {
                [0x4002_2040, 0x4002_2140, 0x5802_6040][unit]
            };
            // Only the first beat reserves the four FIFO entries.
            let level = if stream.cr & bit::CR_PBURST != 0 && stream.ndtr.is_multiple_of(4) {
                self.adc.model.burst_request(unit)
            } else {
                self.adc.model.request(unit)
            };
            return Some((dr, running && level));
        }
        if matches!(request, 76..=78) {
            return self.security_request(request, dir, &self.dma[c].streams[s]);
        }
        self.serial_request(
            request,
            dir == 1,
            false,
            self.dma[c].streams[s].peripheral_size()?,
        )
    }

    pub(super) fn write_dma(&mut self, c: usize, offset: u32, value: u32, lanes: u32) {
        self.deadline.set(None);
        self.lines_dirty = true;
        self.dma_lines_dirty |= 0xff << (8 * c);
        let cr = offset >= reg::STREAM_BASE
            && (offset - reg::STREAM_BASE).is_multiple_of(reg::STREAM_STRIDE);
        let value = if cr { value & !CHSEL } else { value };
        if cr && offset <= reg::STREAM_LAST {
            let i = ((offset - reg::STREAM_BASE) / reg::STREAM_STRIDE) as usize;
            let stream = &mut self.dma[c].streams[i];
            if !stream.enabled() && lanes & (1 << 20) != 0 {
                stream.cr = (stream.cr & !(1 << 20)) | (value & (1 << 20));
            }
            if stream.enabled() && lanes & 1 != 0 && value & 1 == 0 {
                dma::suspend(self, c, i);
                self.dma[c].write(offset, value, lanes);
                self.mdma_request((8 * c + i) as u8);
                return;
            }
        }
        if let Some(s) = self.dma[c].write(offset, value, lanes) {
            match dma::validate_start(self, c, s) {
                DmaStart::Valid => self.service_dma(),
                DmaStart::StaleFlags => self.dma[c].streams[s].cr &= !bit::CR_EN,
                DmaStart::Unsupported(reason) => {
                    self.dma[c].streams[s].cr &= !bit::CR_EN;
                    let channel = c * 8 + s;
                    let request = self.mux.selected_request(channel).unwrap_or(0);
                    let stream = &self.dma[c].streams[s];
                    let reason = if adc_unit(request).is_some()
                        && stream.direction() != 2
                        && (stream.direction() != 0 || stream.peripheral_size().is_none())
                    {
                        "unsupported: ADC DMA requires reads from DR".to_owned()
                    } else {
                        reason
                    };
                    self.attention.set_unsupported_if_absent(|| {
                        format!("{reason} (DMAMUX1 C{channel} DMAREQ_ID={request})")
                    });
                }
            }
        }
    }

    /// Deliver an internal signal transition using RM0433 Tables 126–127 or 129–130.
    pub fn dmamux_edge(&mut self, d3: bool, sync: Option<u8>, trigger: Option<u8>, high: bool) {
        if d3 && self.rcc.bdma_enabled() {
            self.mux2.edge(sync, trigger, high);
            self.service_bdma();
        }
        if !d3 && self.rcc.dma_clocks() != 0 {
            self.mux.edge(sync, trigger, high);
            self.service_dma();
        }
        self.lines_dirty = true;
        self.deadline.set(None);
    }
    pub(super) fn mux_changed(&mut self, channel: usize) -> Result<(), &'static str> {
        self.deadline.set(None);
        self.lines_dirty = true;
        self.adc_changed();
        if self.lptim.configured() {
            self.route_lptim(self.now);
        }
        if let Some(request) = self.mux.selected_request(channel) {
            let s = &self.dma[channel / 8].streams[channel % 8];
            if s.enabled() && s.direction() != 2 && adc_unit(request).is_some() {
                let (controller, index) = (channel / 8, channel % 8);
                if self.route(controller, index, s.direction()).is_none() {
                    return Err("ADC DMA requires reads from DR");
                }
            }
        }
        self.service_dma();
        Ok(())
    }

    /// Deliver a routed peripheral's last single or burst request (zero-based indices).
    pub fn dma_last_request(&mut self, c: usize, i: usize, burst: bool) {
        if self.dma_servicing || c >= 2 || i >= 8 || !self.mux.open(8 * c + i) {
            return;
        }
        self.dma_servicing = true;
        dma::last_request(self, c, i, burst);
        self.dma_servicing = false;
    }

    pub(crate) fn service_dma(&mut self) {
        if self.dma_servicing {
            return;
        }
        self.dma_servicing = true;
        if self.rcc.dma_clocks() != 0 {
            dma::service(self);
        }
        self.clear_timer_requests();
        self.service_bdma();
        self.dma_servicing = false;
    }

    pub(super) fn valid_dma(&self) -> bool {
        self.mux.valid_saved_state()
            && self.dma.iter().all(|d| {
                d.valid_saved_state()
                    && d.streams.iter().all(|s| {
                        // A circular M2M stream would never yield to the CPU.
                        s.cr & CHSEL == 0
                            && (!s.enabled()
                                || match s.direction() {
                                    0 | 1 => true,
                                    2 => s.cr & (bit::CR_CIRC | bit::CR_DBM) == 0,
                                    _ => false,
                                })
                    })
            })
    }
}

impl DmaPort for Stm32h743Bus {
    const DMA1_M2M: bool = true;
    fn source_busy(&self, address: u32) -> bool {
        matches!(m::window(address,1),Some((0,pos)) if self.flash_if.bank_busy(pos))
    }
    fn timer_request(&self, c: usize, s: usize) -> Option<bool> {
        let request = self.mux.selected_request(c * 8 + s)?;
        if !self.mux.open(c * 8 + s) {
            return Some(false);
        }
        if (95..=100).contains(&request) {
            return Some(
                self.hrtim
                    .as_ref()
                    .is_some_and(|h| h.requests & (1 << (request - 95)) != 0),
            );
        }
        let (id, mask) = timer(request)?;
        Some(self.timer_requests.is_requested(id as usize, mask))
    }
    fn timer_burst(&self, address: u32) -> Option<(u32, u32)> {
        crate::tim::TimId::ALL
            .into_iter()
            .zip(&self.tim)
            .find(|(id, _)| id.base() + 0x4c == address)
            .map(|(id, t)| t.dma_window(id.base()))
    }
    fn fixed_write_beats(&self, address: u32) -> u32 {
        if address == 0x4001_77f0
            && let Some(h) = &self.hrtim
        {
            return h.burst_remaining().max(1);
        }
        1
    }
    fn clear_timer_requests(&mut self) {
        if let Some(h) = &mut self.hrtim {
            h.requests = 0;
        }
        if self.timer_requests.pending() {
            self.timer_requests.clear();
            self.deadline.set(None);
        }
    }
    fn dma(&self, c: usize) -> &Dma {
        &self.dma[c]
    }
    fn dma_mut(&mut self, c: usize) -> &mut Dma {
        &mut self.dma[c]
    }
    fn controller_clocked(&self, c: usize) -> bool {
        self.rcc.dma_clocks() & (1 << c) != 0
    }
    fn request_register(&self, c: usize, s: usize, _channel: u32, dir: u32) -> Option<u32> {
        self.route(c, s, dir).map(|(reg, _)| reg)
    }
    fn request(&self, c: usize, s: usize, _channel: u32, dir: u32) -> Option<bool> {
        self.route(c, s, dir)
            .map(|(_, level)| level && self.mux.open(c * 8 + s))
    }
    fn memory_accessible(&mut self, a: u32, width: usize, write: bool) -> bool {
        if !a.is_multiple_of(width as u32) {
            self.diagnostic("DMA memory address is not aligned to MSIZE");
            return false;
        }
        match m::window(a, width as u32) {
            Some((0, _)) => self.master_allowed(a, width, write),
            Some((3..=6, _)) => true,
            None if a >> 28 == 9 => !write,
            None if m::fmc_external(a).is_some() => {
                if self.external.iter().any(Option::is_some)
                    || self.nand.is_some()
                    || self.sdram.iter().any(Option::is_some)
                {
                    // The actual beat checks mode and routing before touching a device.
                    return self.rcc.fmc_enabled();
                }
                self.attention.set_unsupported_if_absent(|| {
                    format!("unsupported: DMA access to FMC external memory at {a:#010x}")
                });
                false
            }
            _ => false,
        }
    }
    fn diagnostic(&mut self, reason: &'static str) {
        self.attention
            .set_unsupported_if_absent(|| format!("unsupported: {reason}"));
    }
    fn read_beat(&mut self, a: u32, size: usize) -> Result<u32, DmaPortError> {
        if !self.master_allowed(a, size, false)
            || matches!(m::window(a, size as u32), Some((1 | 2, _)))
        {
            return Err(DmaPortError);
        }
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        self.read(a, width).map_err(|_| DmaPortError)
    }
    fn write_beat(&mut self, a: u32, size: usize, value: u32) -> Result<(), DmaPortError> {
        if !self.master_allowed(a, size, true)
            || matches!(m::window(a, size as u32), Some((1 | 2, _)))
        {
            return Err(DmaPortError);
        }
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };
        self.write(a, width, value).map_err(|_| DmaPortError)
    }
    fn transfer(
        &mut self,
        _c: usize,
        _s: usize,
        src: u32,
        dst: u32,
        size: usize,
    ) -> Result<(), DmaPortError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };

        // Timer requests can put memory on either side of the transfer.
        let tcm = |a| matches!(m::window(a, size as u32), Some((1 | 2, _)));
        if !self.master_allowed(src, size, false)
            || !self.master_allowed(dst, size, true)
            || tcm(src)
            || tcm(dst)
        {
            return Err(DmaPortError);
        }
        if !(src | dst).is_multiple_of(size as u32) {
            return Err(DmaPortError);
        }
        self.read(src, width)
            .and_then(|value| self.write(dst, width, value))
            .map_err(|_| DmaPortError)
    }
    fn acknowledge(&mut self, c: usize, s: usize) {
        self.mux.acknowledge(c * 8 + s);
    }
    fn dma_irq_dirty(&mut self, controller: usize, stream: usize) {
        self.dma_lines_dirty |= 1 << (controller * 8 + stream);
        self.lines_dirty = true
    }
    fn transfer_complete(&mut self, c: usize, s: usize) {
        self.mdma_request((8 * c + s) as u8);
        let stream = &self.dma[c].streams[s];
        if stream.direction() == 0
            && stream.cr & (bit::CR_CIRC | bit::CR_DBM) == 0
            && let Some(unit) = self.mux.selected_request(c * 8 + s).and_then(adc_unit)
        {
            self.adc.model.dma_done(unit);
            self.adc_changed();
            return;
        }
        if stream.par == HASH_BASE + 4
            && stream.direction() == 1
            && self.mux.selected_request(c * 8 + s) == Some(78)
            && let Some(sec) = &mut self.security
        {
            if let Err(reason) = sec.hash.dma_complete_at(self.now.0) {
                self.attention
                    .set_unsupported_if_absent(|| format!("unsupported: {reason}"))
            }
            self.security_changed()
        }
    }
}

impl Stm32h743Bus {
    pub(crate) fn adc_batch_end(&self, limit: Tick) -> Option<Tick> {
        let next = self.adc.next?;
        if next >= limit || self.power != PowerState::Run {
            return None;
        }
        self.next_event();
        self.adc.batch_end.get().map(|end| end.min(limit))
    }

    // RM0433 §§2.3, 17.3, 25.4. A single direct circular stream per
    // converter, writing only D2 SRAM. Keep all competing deadlines exact.
    pub(super) fn circular_deadline(&self, limit: Tick) -> Option<Tick> {
        let next = self.adc.next?;
        if next >= limit
            || self.power != PowerState::Run
            || self.adc.watched != 0
            || self.adc.pads
            || self.rcc.bdma_enabled()
            || self.timer_requests.pending()
        {
            return None;
        }
        if self.adc.model.packed() {
            return None;
        }
        let mut units = self.adc.model.circular_units()?;
        for c in 0..2 {
            if !self.controller_clocked(c) {
                continue;
            }
            for (i, s) in self.dma[c].streams.iter().enumerate() {
                if !s.enabled() || s.ndtr == 0 {
                    continue;
                }
                let Some(unit) = self.mux.selected_request(c * 8 + i).and_then(adc_unit) else {
                    // Other streams must be dormant until their peripheral event.
                    if s.direction() == 2 || self.route(c, i, s.direction())?.1 {
                        return None;
                    }
                    continue;
                };
                if units & (1 << unit) == 0
                    || s.direction() != 0
                    || self.route(c, i, 0)?.0 != s.par
                    || s.cr & (bit::CR_TCIE | bit::CR_HTIE | bit::CR_PBURST | bit::CR_MBURST) != 0
                    || s.peripheral_size() != s.memory_size()
                    || !s
                        .active_memory()
                        .is_multiple_of(s.peripheral_size()? as u32)
                    || !matches!(
                        m::window(s.active_memory(), s.circular_span()?),
                        Some((4, _))
                    )
                {
                    return None;
                }
                units &= !(1 << unit);
            }
        }
        if units != 0 {
            return None;
        }
        Some(limit)
    }

    // Replay in tick order, leaving coincident events to normal arbitration.
    // MMIO and D2 data accesses have already advanced through their own ticks.
    pub(crate) fn drain_circular_before(&mut self, end: Tick) {
        while let Some(at) = self.adc.next
            && at < end
        {
            self.now = at;
            self.advance_adc(at);
            if (0..3).any(|i| self.adc.model.request(i)) {
                self.service_dma();
            }
        }
    }
}
