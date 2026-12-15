//! RM0433 Rev 9 §2.1 Table 3 pp.104–105, §17.3.1 Table 123 p.696.
//! DMAMUX1 routes levels, never pulses or queued credits.
use super::*;
use essiun_st_ip::dma::{self, Dma, DmaPort, DmaPortError, DmaStart, bit, reg};

pub(crate) const IRQS: [usize; 16] = [
    11, 12, 13, 14, 15, 16, 17, 47, 56, 57, 58, 59, 60, 68, 69, 70,
];
const CHSEL: u32 = 7 << 25;

impl Stm32h743Bus {
    pub(crate) fn dma_line(&self, index: usize) -> bool {
        self.controller_clocked(index / 8) && self.dma[index / 8].irq(index % 8)
    }

    fn route(&self, c: usize, s: usize, dir: u32) -> Option<(UsartId, u32)> {
        let id = self.mux.selected_request(8 * c + s)?;
        // RM0433 Rev 9 §17.3.2 Tables 124–125 pp.697–699: RX immediately precedes TX on all eight instances.
        let rx = id.checked_sub(dir as u8)?;
        let i = [41, 43, 45, 63, 65, 71, 79, 81]
            .iter()
            .position(|&v| v == rx)?;
        let uart = UsartId::ALL[i];
        let reg = if dir == 0 {
            usart::reg::RDR
        } else {
            usart::reg::TDR
        };
        Some((uart, uart.base() + reg))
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
                    // RM0433 Rev 9 §17.3.2 Tables 124–125 pp.697–699. TIM1–4, TIM8, TIM5, TIM6/7, TIM15–17.
                    let timer =
                        matches!(request, 11..=32 | 47..=53 | 55..=60 | 69 | 70 | 105..=112);
                    let reason = if timer && self.dma[c].streams[s].direction() != 2 {
                        "unsupported: TIM DMA request".to_owned()
                    } else {
                        reason
                    };
                    self.unsupported.get_or_insert_with(|| {
                        format!("{reason} (DMAMUX1 C{channel} DMAREQ_ID={request})")
                    });
                }
            }
        }
    }

    pub(crate) fn service_dma(&mut self) {
        if self.rcc.dma_clocks() != 0 {
            dma::service(self);
        }
        self.service_bdma();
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
        self.route(c, s, dir).map(|(_, reg)| reg)
    }
    fn request(&self, c: usize, s: usize, _channel: u32, dir: u32) -> Option<bool> {
        // A live mux rewrite must never feed an unrelated PAR, even for circular DMA.
        let (id, reg) = self.route(c, s, dir)?;
        if reg != self.dma[c].streams[s].par {
            return None;
        }
        let u = self.usart(id);
        Some(
            self.rcc.usart_enabled(id)
                && if dir == 0 {
                    u.rx_enabled() && u.rx_dma_request()
                } else {
                    u.tx_enabled() && u.tx_dma_request()
                },
        )
    }
    fn memory_accessible(&mut self, a: u32, width: usize, write: bool) -> bool {
        match m::window(a, width as u32) {
            Some((0, _)) => !write,
            Some((3..=6, _)) => true,
            None if m::fmc_external(a).is_some() => {
                self.unsupported.get_or_insert_with(|| {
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
        // Only memory and the validated RDR/TDR are reachable. Neither re-enters DMA.
        if !dst.is_multiple_of(size as u32) {
            return Err(DmaPortError);
        }
        self.read(src, width)
            .and_then(|value| self.write(dst, width, value))
            .map_err(|_| DmaPortError)
    }
    fn dma_irq_dirty(&mut self) {
        self.lines_dirty = true
    }
    fn transfer_complete(&mut self, _c: usize, _s: usize) {}
}
