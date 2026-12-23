//! RM0433 Rev 9 §2.1 Table 3 pp.104–105, §17.3.1 Table 123 p.696.
//! Serial requests are levels. Timer requests last one DMA pass.
use super::*;
use essiun_st_ip::dma::{self, Dma, DmaPort, DmaPortError, DmaStart, bit, reg};

pub(crate) const IRQS: [usize; 16] = [
    11, 12, 13, 14, 15, 16, 17, 47, 56, 57, 58, 59, 60, 68, 69, 70,
];
// RM0433 DMAMUX1 (Rev 9 Tables 124–125), checked against
// stm32-metapac 21 STM32H743ZI. TIM4_CH4 and TIM15_CH2 have no line.
fn timer(request: u8) -> Option<(TimId, u8)> {
    use TimId::*;
    use essiun_st_ip::tim::dma_request::{CC1, UP};
    Some(match request {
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
fn trigger_or_commutation(request: u8) -> bool {
    matches!(request, 16 | 17 | 28 | 52 | 53 | 60 | 107 | 108)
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
        // ES0392 §2.2.28: ideal AHB transfers, no input corruption.
        if request == 78 && dir == 1 && self.hash.is_some() {
            return Some((
                HASH_BASE + 4,
                self.hash_div() != 0 && self.hash.as_ref()?.request(),
            ));
        }
        self.serial_request(
            request,
            dir == 1,
            false,
            self.dma[c].streams[s].peripheral_size()?,
        )
    }

    pub(super) fn write_dma(&mut self, c: usize, offset: u32, value: u32, lanes: u32) {
        self.lines_dirty = true;
        let cr = offset >= reg::STREAM_BASE
            && (offset - reg::STREAM_BASE).is_multiple_of(reg::STREAM_STRIDE);
        let value = if cr { value & !CHSEL } else { value };
        if let Some(s) = self.dma[c].write(offset, value, lanes) {
            match dma::validate_start(self, c, s) {
                DmaStart::Valid => self.service_dma(),
                DmaStart::StaleFlags => self.dma[c].streams[s].cr &= !bit::CR_EN,
                DmaStart::Unsupported(reason) => {
                    self.dma[c].streams[s].cr &= !bit::CR_EN;
                    let channel = c * 8 + s;
                    let request = self.mux.selected_request(channel).unwrap_or(0);
                    let reason = if trigger_or_commutation(request)
                        && self.dma[c].streams[s].direction() != 2
                    {
                        "unsupported: TIM DMA request".to_owned()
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

    pub(super) fn mux_changed(&mut self, channel: usize) -> Result<(), &'static str> {
        if let Some(request) = self.mux.selected_request(channel) {
            let s = &self.dma[channel / 8].streams[channel % 8];
            if s.enabled() && s.direction() != 2 && trigger_or_commutation(request) {
                return Err("TIM DMA request");
            }
        }
        self.service_dma();
        Ok(())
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
            && self.dma.iter().enumerate().all(|(c, d)| {
                d.valid_saved_state()
                    && d.streams.iter().enumerate().all(|(i, s)| {
                        // A circular M2M stream would never yield to the CPU.
                        s.cr & CHSEL == 0
                            && (!s.enabled()
                                || match s.direction() {
                                    0 | 1 if self.timer_request(c, i).is_some() => {
                                        !self.timer_dmar(s.par)
                                    }
                                    0 | 1 => s.cr & bit::CR_PINC == 0,
                                    2 => s.cr & (bit::CR_CIRC | bit::CR_DBM) == 0,
                                    _ => false,
                                })
                    })
            })
    }
}

impl DmaPort for Stm32h743Bus {
    const DMA1_M2M: bool = true;
    fn timer_request(&self, c: usize, s: usize) -> Option<bool> {
        let (id, mask) = timer(self.mux.selected_request(c * 8 + s)?)?;
        Some(self.timer_requests.is_requested(id as usize, mask))
    }
    fn timer_dmar(&self, address: u32) -> bool {
        TimId::ALL
            .iter()
            .any(|id| address & !3 == id.base() + crate::tim::reg::DMAR)
    }
    fn clear_timer_requests(&mut self) {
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
        // A live mux rewrite must never feed an unrelated PAR, even for circular DMA.
        let (reg, level) = self.route(c, s, dir)?;
        let stream = &self.dma[c].streams[s];
        (reg == stream.par && stream.cr & bit::CR_PINC == 0).then_some(level)
    }
    fn memory_accessible(&mut self, a: u32, width: usize, write: bool) -> bool {
        match m::window(a, width as u32) {
            Some((0, _)) => !write,
            Some((3..=6, _)) => true,
            None if m::fmc_external(a).is_some() => {
                self.attention.set_unsupported_if_absent(|| {
                    format!("unsupported: DMA access to FMC external memory at {a:#010x}")
                });
                false
            }
            _ => false,
        }
    }
    fn transfer(&mut self, src: u32, dst: u32, size: usize) -> Result<(), DmaPortError> {
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            _ => AccessWidth::Word,
        };

        // Timer requests can put memory on either side of the transfer.
        let tcm = |a| matches!(m::window(a, size as u32), Some((1 | 2, _)));
        if tcm(src) || tcm(dst) || !dst.is_multiple_of(size as u32) {
            return Err(DmaPortError);
        }
        self.read(src, width)
            .and_then(|value| self.write(dst, width, value))
            .map_err(|_| DmaPortError)
    }
    fn dma_irq_dirty(&mut self) {
        self.lines_dirty = true
    }
    fn transfer_complete(&mut self, c: usize, s: usize) {
        let stream = &self.dma[c].streams[s];
        if stream.par == HASH_BASE + 4
            && stream.direction() == 1
            && self.mux.selected_request(c * 8 + s) == Some(78)
            && let Some(h) = &mut self.hash
        {
            if let Err(reason) = h.dma_complete_at(self.now.0) {
                self.attention
                    .set_unsupported_if_absent(|| format!("unsupported: {reason}"))
            }
            self.hash_changed()
        }
    }
}
