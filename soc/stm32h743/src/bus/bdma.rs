//! RM0433 Rev 9 §16.3 Table 118 p.673, §17.3.3 Table 128 p.700.
//! D3 request lines are levels, independent of DMAMUX1.
use super::*;
use mimop_stm32_common::ip::dma_channel::{
    self as channel, ChannelDmaPort, DmaPortError, DmaStart, bit::*, reg::*,
};

pub type Bdma = channel::ChannelDma<8, 8>;
const fn control(i: usize) -> u32 {
    CHANNEL_BASE + CHANNEL_STRIDE * i as u32
}

impl Stm32h743Bus {
    pub(crate) fn bdma_line(&self, i: usize) -> bool {
        self.rcc.bdma_enabled() && self.bdma.irq(i)
    }

    // RM0433 Rev 9 §17.3.3 Table 128 p.700, stm32h743v/dmamux2/ccr.rs DMAREQ_ID_A and
    // stm32h7xx-hal/src/dma/bdma.rs peripheral mappings.
    fn bdma_route(&self, i: usize) -> Result<(), &'static str> {
        let cr = self.bdma.read(control(i));
        if cr & EN == 0 || cr & MEM2MEM != 0 {
            return Ok(());
        }
        Err(match self.mux2.selected_request(i) {
            Some(9..=14) if cr & PINC != 0 => "BDMA incrementing serial peripheral address",
            None | Some(1..=12) => return Ok(()),

            Some(13 | 14) if cr & (3 << 8) == 0 => return Ok(()),
            Some(13 | 14) => "I2C4 BDMA peripheral width",
            Some(15 | 16) => "SAI4 BDMA request",
            Some(17) if cr & (PINC | DIR) != 0 => "ADC3 BDMA requires fixed reads",
            Some(17) if self.bdma.read(control(i) + 8) != 0x5802_6040 => {
                "ADC3 BDMA requires ADC3_DR"
            }
            Some(17) => return Ok(()),
            _ => "reserved DMAMUX2 BDMA request",
        })
    }
    pub(super) fn write_bdma(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        self.lines_dirty = true;
        self.bdma_lines_dirty = true;
        if let Some(i) = self.bdma.write(offset, value, lanes) {
            let result = match channel::validate_start(self, 0, i) {
                DmaStart::Valid => self.bdma_route(i),
                DmaStart::Unsupported(reason) => Err(reason),
            };
            if result.is_err() {
                self.bdma.write(offset, 0, EN);
                return result;
            }
            self.service_bdma();
        }
        Ok(())
    }
    pub(super) fn write_mux2(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        let old = self.mux2.read(offset);
        self.lines_dirty = true;
        let result = match self.mux2.write(offset, value, lanes) {
            Some(reason) => Err(reason),
            None if offset < 32 => self.bdma_route(offset as usize / 4),
            None => Ok(()),
        };
        if result.is_err() {
            self.mux2.write(offset, old, !0);
        } else {
            if self.lptim.configured() {
                self.route_lptim(self.now);
            }
            self.service_bdma();
        }
        result
    }
    pub(super) fn valid_bdma(&self) -> bool {
        self.bdma.valid_saved_state()
            && self.mux2.valid_saved_state()
            && (0..8).all(|i| {
                self.bdma_route(i).is_ok()
                    && (self.bdma.read(control(i)) & EN == 0
                        || channel::validate_start(self, 0, i) == DmaStart::Valid)
            })
    }
    pub(super) fn bdma_running(&self) -> bool {
        self.rcc.bdma_enabled()
            && match self.power {
                PowerState::Run => true,
                PowerState::Sleep => self.rcc.sleep_gate((crate::rcc::registers::AHB4ENR, 21)),
                PowerState::StopRunD3 => self.autonomous(0),
                _ => false,
            }
    }
    pub(super) fn service_bdma(&mut self) {
        if !self.bdma_running() || self.servicing_bdma {
            return;
        }
        // D3 MMIO writes may themselves change a request level.
        self.servicing_bdma = true;
        let mut passes = 0;
        while self.bdma_running() && (0..8).any(|i| self.bdma.serviceable(i, self.request(0, i))) {
            passes += 1;
            if passes > 65535 {
                self.attention
                    .set_unsupported_if_absent(|| "unsupported: BDMA request cycle".into());
                break;
            }
            channel::service(self, 0);
        }
        self.servicing_bdma = false;
    }
}

// RM0433 Rev 9 §2.1 Table 3 pp.104–105. Full-width bounds and peripheral holes are checked by the bus.
fn d3(a: u32, size: usize) -> Result<AccessWidth, DmaPortError> {
    if !matches!(m::window(a, size as u32), Some((5 | 6, _)))
        && !(0x58000000..0x58030000).contains(&a)
    {
        return Err(DmaPortError);
    }
    Ok(match size {
        1 => AccessWidth::Byte,
        2 => AccessWidth::HalfWord,
        _ => AccessWidth::Word,
    })
}
impl ChannelDmaPort<8, 8> for Stm32h743Bus {
    fn dma(&self, _: usize) -> &Bdma {
        &self.bdma
    }
    fn dma_mut(&mut self, _: usize) -> &mut Bdma {
        &mut self.bdma
    }
    fn controller_clocked(&self, _: usize) -> bool {
        self.rcc.bdma_enabled()
    }
    fn request(&self, _: usize, i: usize) -> bool {
        let cr = self.bdma.read(control(i));
        if cr & EN == 0 {
            return false;
        }
        let Some(request) = self.mux2.selected_request(i) else {
            return false;
        };
        if !self.mux2.open(i) {
            return false;
        }
        if request <= 8 {
            return self.mux2.generated(request);
        }
        if request == 17 {
            return cr & MEM2MEM == 0
                && self.adc.model.request(2)
                && match self.power {
                    PowerState::Sleep => self.rcc.sleep_gate((crate::rcc::registers::AHB4ENR, 21)),
                    PowerState::StopRunD3 => self.autonomous(0),
                    PowerState::Run => true,
                    _ => false,
                };
        }
        let width = 1 << ((cr >> 8) & 3);
        let Some((reg, level)) = self.serial_request(request, cr & DIR != 0, true, width) else {
            return false;
        };
        let par = self.bdma.read(control(i) + 8);
        // An off-domain CPAR must still attempt the transfer to raise TEIF.
        level && (reg == par || d3(par, width).is_err())
    }
    fn check_item(
        &mut self,
        _: usize,
        _: usize,
        _: u32,
        par: u32,
        mar: u32,
    ) -> Result<(), DmaPortError> {
        if self.power == PowerState::StopRunD3 {
            for addr in [par, mar] {
                let reason = match m::window(addr, 1) {
                    Some((5, _)) if !self.autonomous(29) => "SRAM4AMEN",
                    Some((6, _)) if !self.autonomous(28) => "BKPRAMAMEN",
                    _ => continue,
                };
                self.attention.set_unsupported_if_absent(|| {
                    format!("unsupported: BDMA in CStop requires {reason} at {addr:#010x}")
                });
                return Err(DmaPortError);
            }
        }
        Ok(())
    }
    fn read(&mut self, a: u32, size: usize) -> Result<u32, DmaPortError> {
        if !self.master_allowed(a, size, false) {
            return Err(DmaPortError);
        }
        self.read(a, d3(a, size)?).map_err(|_| DmaPortError)
    }
    fn write(&mut self, a: u32, size: usize, v: u32) -> Result<(), DmaPortError> {
        if !self.master_allowed(a, size, true) {
            return Err(DmaPortError);
        }
        self.write(a, d3(a, size)?, v).map_err(|_| DmaPortError)
    }
    fn item_transferred(&mut self, _: usize, i: usize) {
        if self.bdma.read(control(i)) & MEM2MEM == 0 {
            self.mux2.acknowledge(i);
            self.lines_dirty = true;
        }
    }
    fn dma_irq_dirty(&mut self) {
        self.lines_dirty = true;
        self.bdma_lines_dirty = true;
    }
    // RM0433 Rev 9 §16.3.5. Only transfer errors clear EN in hardware.
    fn transfer_complete(&mut self, _: usize, i: usize) {
        if i < 2 && self.bdma.irq(i) {
            self.mux2.edge(None, Some(28 + i as u8), true);
        }
        if self.mux2.selected_request(i) == Some(17)
            && self.bdma.read(control(i)) & (MEM2MEM | DBM | CIRC) == 0
        {
            self.adc.model.dma_done(2);
            self.adc_changed()
        }
    }
}
