//! RP2040 QSPI pin, pad, SSI and XIP control registers.
//! The XIP cache and cache-as-SRAM window are not modelled;
//! FLUSH completes immediately; after reset, STAT.FLUSH_READY reads set.

mod stream;
use crate::bus::WriteKind;
use mimop::components::spi_nor::{LineLevel, LineLevels, SpiNor};
use mimop_rp_common::dw_apb_ssi::{DwApbSsi, XipReadiness};
use mimop_rp_common::io_bank::{QspiIo, QspiSource};

const PAD_RESET: [u32; 7] = [0, 0x56, 0x52, 0x52, 0x52, 0x52, 0x5a];

/// QSPI register and flash protocol state shared by the XIP and SIO paths.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Qspi {
    pub(crate) stream: stream::Stream,
    pub ssi: DwApbSsi,
    pub flash: SpiNor,
    pub(crate) io: QspiIo,
    #[serde(skip)]
    pub(crate) source: QspiSource,
    pads: [u32; 7],
    xip_ctrl: [u32; 9],
}

impl Default for Qspi {
    fn default() -> Self {
        Self {
            stream: Default::default(),
            ssi: DwApbSsi::default(),
            flash: SpiNor::default(),
            io: QspiIo::new(6, &PAD_RESET),
            source: Default::default(),
            pads: PAD_RESET,
            xip_ctrl: [3, 0, 3, 0, 0, 0, 0, 0, 0],
        }
    }
}

impl Qspi {
    pub(crate) fn validate_restored(
        &self,
        flash_size: usize,
    ) -> Result<(), mimop::state::StateError> {
        use mimop::state::StateError;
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
        self.io.reset_io();
        let lines = self.lines();
        self.ssi
            .set_cs_override(None, now, &mut self.flash, storage, lines);
    }
    /// Restore QSPI pad reset settings.
    pub fn reset_pads(&mut self) {
        self.pads = PAD_RESET;
        for i in 1..7 {
            self.io.configure(i * 4, self.pads[i as usize], self.source);
        }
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

    fn signals(&self, bootsel: bool) -> QspiSource {
        QspiSource {
            bootsel,
            cs_low: self.ssi.own_ss_low(),
            ..self.source
        }
    }
    pub fn ss_level(&self, bootsel: bool) -> bool {
        self.hi_in(bootsel) & 2 != 0
    }
    pub fn hi_in(&self, bootsel: bool) -> u32 {
        self.io.inputs(self.signals(bootsel))
    }
    pub(crate) fn settle(&mut self, bootsel: bool) -> u32 {
        self.source = self.signals(bootsel);
        self.io.settle(self.source);
        self.io.inputs(self.source)
    }

    fn cs_override(&self) -> Option<bool> {
        if self.io.bank.funcsel(1) != 0 {
            return None;
        }
        match (self.io.bank.read(12) >> 8) & 3 {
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
            0x4001_8000 => self.io.read(offset, self.signals(bootsel), 0),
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
            0x4001_8000 => {
                self.io.write(offset, value, kind, self.source);
                if offset == 12 {
                    let override_cs = self.cs_override();
                    self.ssi
                        .set_cs_override(override_cs, now, &mut self.flash, storage, lines);
                }
            }
            0x4002_0000 if offset < 0x1c => {
                let index = (offset / 4) as usize;
                let mask = if index == 0 { 1 } else { 0xff };
                self.pads[index] = kind.apply(self.pads[index], value) & mask;
                self.io.configure(offset, self.pads[index], self.source);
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
