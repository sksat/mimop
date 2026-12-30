//! RP2040 QSPI pin, pad, SSI and XIP control registers.
//! The XIP cache and cache-as-SRAM window are not modelled;
//! FLUSH completes immediately; after reset, STAT.FLUSH_READY reads set.

mod stream;
use crate::bus::WriteKind;
use mimop_peripheral_ip::dw_apb_ssi::{DwApbSsi, XipReadiness};
use mimop_peripheral_ip::spi_nor::{LineLevel, LineLevels, SpiNor};

/// QSPI register and flash protocol state shared by the XIP and SIO paths.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Qspi {
    pub(crate) stream: stream::Stream,
    pub ssi: DwApbSsi,
    pub flash: SpiNor,
    ctrl: [u32; 6],
    irq: [u32; 9],
    pads: [u32; 7],
    xip_ctrl: [u32; 9],
}

impl Default for Qspi {
    fn default() -> Self {
        Self {
            stream: Default::default(),
            ssi: DwApbSsi::default(),
            flash: SpiNor::default(),
            ctrl: [0x1f; 6],
            irq: [0; 9],
            // pads_qspi.h: SCLK, SD0..SD3, SS reset values.
            pads: [0, 0x56, 0x52, 0x52, 0x52, 0x52, 0x5a],
            xip_ctrl: [3, 0, 3, 0, 0, 0, 0, 0, 0],
        }
    }
}

impl Qspi {
    pub(crate) fn validate_restored(
        &self,
        flash_size: usize,
    ) -> Result<(), mimop_core::state::StateError> {
        use mimop_core::state::StateError;
        if !self.stream.valid() {
            return Err(StateError::InvalidState("XIP stream".into()));
        }
        if self.flash.capacity != flash_size {
            return Err(StateError::InvalidState(
                "SPI NOR capacity differs from bus flash".into(),
            ));
        }
        self.ssi
            .validate_restored()
            .map_err(|reason| StateError::InvalidState(reason.into()))
    }
    /// Reset the controller while preserving nonvolatile flash state.
    pub fn reset_ssi(&mut self, storage: &mut [u8]) {
        self.ssi.chip_reset(&mut self.flash, storage);
    }
    /// Reset IO overrides and release their SSI chip select override.
    pub fn reset_io(&mut self, now: u64, storage: &mut [u8]) {
        self.ctrl = [0x1f; 6];
        self.irq = [0; 9];
        let lines = self.lines();
        self.ssi
            .set_cs_override(None, now, &mut self.flash, storage, lines);
    }
    /// Restore QSPI pad reset settings.
    pub fn reset_pads(&mut self) {
        self.pads = Self::default().pads;
    }
    /// Restore the instant flush XIP controller state.
    pub fn reset_xip_ctrl(&mut self) {
        self.xip_ctrl = Self::default().xip_ctrl;
        self.stream = Default::default();
    }
    /// Whether an address belongs to a QSPI related register bank.
    pub fn contains(addr: u32) -> bool {
        (0x1400_0000..0x1400_4000).contains(&addr)
            || (0x1800_0000..0x1800_1000).contains(&addr)
            || (0x4001_8000..0x4001_c000).contains(&addr)
            || (0x4002_0000..0x4002_4000).contains(&addr)
    }

    /// Effective input bias of the four serial data lanes.
    pub fn lines(&self) -> LineLevels {
        LineLevels(std::array::from_fn(|lane| {
            let pad = self.pads[lane + 2];
            if pad & 0x80 == 0 {
                LineLevel::Driven
            } else if pad & 0x08 != 0 {
                LineLevel::PullUp
            } else if pad & 0x04 != 0 {
                LineLevel::PullDown
            } else {
                LineLevel::Floating
            }
        }))
    }

    /// Sampled QSPI SS level after override and BOOTSEL effects.
    pub fn ss_level(&self, bootsel: bool) -> bool {
        match (self.ctrl[1] >> 8) & 3 {
            2 => false,
            3 => true,
            _ => !bootsel && !self.ssi.own_ss_low(),
        }
    }

    /// QSPI input bits in the SIO GPIO_HI_IN layout.
    pub fn hi_in(&self, bootsel: bool) -> u32 {
        let mut bits = u32::from(self.ss_level(bootsel)) << 1;
        let sclk_pad = self.pads[1];
        if sclk_pad & 0x80 != 0 && sclk_pad & 0x08 != 0 {
            bits |= 1;
        }
        for lane in 0..4 {
            let pad = self.pads[lane + 2];
            if pad & 0x80 == 0 || pad & 0x08 != 0 {
                bits |= 1 << (lane + 2);
            }
        }
        bits
    }

    fn status(&self, pin: usize, bootsel: bool) -> u32 {
        u32::from(self.hi_in(bootsel) & (1 << pin) != 0) << 17
    }

    fn cs_override(&self) -> Option<bool> {
        match (self.ctrl[1] >> 8) & 3 {
            2 => Some(true),
            3 => Some(false),
            _ => None,
        }
    }

    /// Whether the current SSI and CS state permits XIP reads.
    pub fn readiness(&self) -> XipReadiness {
        if self.cs_override().is_some() {
            XipReadiness::Busy
        } else {
            self.ssi.xip_readiness(&self.flash)
        }
    }

    /// Inspect registers without advancing or consuming timed SSI state.
    pub fn peek(&self, addr: u32, bootsel: bool) -> u32 {
        let base = addr & !0x3fff;
        let offset = addr & 0xfff;
        match base {
            0x1800_0000 => self.ssi.peek_reg(offset),
            0x4001_8000 if offset < 0x30 => {
                if offset & 4 != 0 {
                    self.ctrl[(offset / 8) as usize]
                } else {
                    self.status((offset / 8) as usize, bootsel)
                }
            }
            0x4001_8000 if (0x30..=0x54).contains(&offset) => {
                if offset == 0x30 {
                    return 0;
                }
                let index = ((offset - 0x34) / 4) as usize;
                if index % 3 == 2 {
                    self.irq[index - 2] & self.irq[index - 1]
                } else {
                    self.irq[index]
                }
            }
            0x4002_0000 => self.pads.get((offset / 4) as usize).copied().unwrap_or(0),
            0x1400_0000 => {
                if offset == 8 {
                    3
                } else {
                    self.xip_ctrl
                        .get((offset / 4) as usize)
                        .copied()
                        .unwrap_or(0)
                }
            }
            _ => 0,
        }
    }

    /// Timed SSI reads can advance transfers; other registers are pure reads.
    pub fn read(&mut self, addr: u32, now: u64, storage: &mut [u8], bootsel: bool) -> u32 {
        if (0x1800_0000..0x1800_1000).contains(&addr) {
            let lines = self.lines();
            self.ssi
                .read_reg(addr & 0xfff, now, &mut self.flash, storage, lines)
        } else {
            self.peek(addr, bootsel)
        }
    }

    /// Write a QSPI register and route CS changes through the SSI model.
    pub fn write(&mut self, addr: u32, value: u32, kind: WriteKind, now: u64, storage: &mut [u8]) {
        let base = addr & !0x3fff;
        let offset = addr & 0xfff;
        let lines = self.lines();
        match base {
            0x1800_0000 => {
                let effective = if kind == WriteKind::Normal {
                    value
                } else {
                    kind.apply(
                        self.ssi
                            .read_reg(offset, now, &mut self.flash, storage, lines),
                        value,
                    )
                };
                self.ssi
                    .write_reg(offset, effective, now, &mut self.flash, storage, lines);
            }
            0x4001_8000 if offset < 0x30 && offset & 4 != 0 => {
                let pin = (offset / 8) as usize;
                self.ctrl[pin] = kind.apply(self.ctrl[pin], value) & 0x0001_ffff;
                if pin == 1 {
                    let override_cs = self.cs_override();
                    self.ssi
                        .set_cs_override(override_cs, now, &mut self.flash, storage, lines);
                }
            }
            0x4001_8000 if (0x34..=0x54).contains(&offset) => {
                let index = ((offset - 0x34) / 4) as usize;
                if index % 3 != 2 {
                    self.irq[index] = kind.apply(self.irq[index], value) & 0x00ff_ffff;
                }
            }
            0x4002_0000 if offset < 0x1c => {
                let index = (offset / 4) as usize;
                let mask = if index == 0 { 1 } else { 0xff };
                self.pads[index] = kind.apply(self.pads[index], value) & mask;
            }
            0x1400_0000 if offset < 0x24 => {
                let index = (offset / 4) as usize;
                if !matches!(index, 1..=4) {
                    self.xip_ctrl[index] = kind.apply(self.xip_ctrl[index], value);
                }
            }
            _ => {}
        }
    }
}
