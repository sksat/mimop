use super::*;
use crate::{af::QUADSPI, gpio::Pad};
use mimop::components::spi_nor::{LineLevel, LineLevels, SpiNor};
use mimop::state::RestoreState;
use mimop_stm32_common::ip::quadspi::{QuadSpi, Wire, reg::DR};
use serde::{Deserialize, Serialize};

pub(crate) const GATE: (u32, u32) = (crate::rcc::registers::AHB3ENR, 14);
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QspiWiring {
    pub clk: Pad,
    pub ncs: Pad,
    pub io: [Pad; 4],
    pub gates: Vec<(Pad, bool)>,
}
impl QspiWiring {
    fn valid(&self) -> bool {
        [self.clk, self.ncs]
            .into_iter()
            .chain(self.io)
            .chain(self.gates.iter().map(|g| g.0))
            .all(|(_, i)| i < 16)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Flash {
    wiring: QspiWiring,
    chip: SpiNor,
    storage: Vec<u8>,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub(super) struct Port {
    ip: QuadSpi,
    devices: Vec<Flash>,
    #[serde(skip)]
    pub(super) due: Option<Tick>,
    #[serde(skip)]
    pub(super) lines_dirty: bool,
}
impl Port {
    pub(super) fn mdma_flags(&self) -> u32 {
        if self.ip.kernel_ratio().is_some() {
            self.ip.status() & 6
        } else {
            0
        }
    }
    pub(super) fn line(&self) -> bool {
        self.ip.kernel_ratio().is_some() && self.ip.irq()
    }
    pub(super) fn reset(&mut self) {
        for f in &mut self.devices {
            f.chip.set_selected(false, &mut f.storage)
        }
        self.ip = QuadSpi::default();
        self.due = None;
        self.lines_dirty = true;
    }
    pub(super) fn detach(&mut self) {
        self.devices.clear()
    }
}
struct Pins<'a> {
    gpio: &'a [GpioPort; 11],
    devices: &'a mut [Flash],
    bank_two: bool,
}
fn routed(gpio: &[GpioPort; 11], signal: usize, pad: Pad) -> bool {
    QUADSPI[signal]
        .iter()
        .any(|&(p, i, af)| pad == (p, i) && Stm32h743Bus::pad_alternate(&gpio[p as usize], i, af))
}
impl Wire for Pins<'_> {
    fn select(&mut self, on: bool) {
        for f in &mut *self.devices {
            let w = &f.wiring;
            let selected = on
                && !self.bank_two
                && routed(self.gpio, 0, w.clk)
                && routed(self.gpio, 1, w.ncs)
                && w.gates.iter().all(|&((p, i), level)| {
                    (self.gpio[p as usize].pad_levels() & (1 << i) != 0) == level
                });
            f.chip.set_selected(selected, &mut f.storage);
        }
    }
    fn shift(&mut self, bits: u32, count: u8, lanes: u8) -> u32 {
        // An external gate can move while nCS is low.
        self.select(true);
        let mut value = 0;
        for f in &mut *self.devices {
            let mut mask = 0;
            let lines = LineLevels(std::array::from_fn(|i| {
                if routed(self.gpio, i + 2, f.wiring.io[i]) {
                    mask |= 1u32 << i;
                    LineLevel::Driven
                } else {
                    LineLevel::Floating
                }
            }));
            // SpiNor samples the input pads. Its output also needs the return path.
            let output = f.chip.shift(bits, count, lanes, lines, &mut f.storage);
            let connected = match lanes {
                1 => (mask >> 1 & 1) * u32::MAX,
                2 => (mask & 3) * 0x55555555,
                _ => mask * 0x11111111,
            };
            value |= output & connected;
        }
        value
    }
}
impl Stm32h743Bus {
    pub fn attach_qspi_flash(&mut self, wiring: QspiWiring, chip: SpiNor) -> usize {
        assert!(wiring.valid());
        let id = self.qspi.devices.len();
        self.qspi.devices.push(Flash {
            wiring,
            storage: vec![255; chip.capacity],
            chip,
        });
        id
    }
    pub fn qspi_storage(&self, id: usize) -> &[u8] {
        &self.qspi.devices[id].storage
    }
    pub fn qspi_storage_mut(&mut self, id: usize) -> &mut [u8] {
        &mut self.qspi.devices[id].storage
    }
    fn qspi_ratio(&self) -> Result<Option<(u64, u64)>, &'static str> {
        if self.power.deep() {
            Ok(None)
        } else {
            self.rcc.qspi_ratio(self.power == PowerState::Sleep)
        }
    }
    pub(super) fn valid_qspi(&self, tick: Tick) -> bool {
        self.qspi.ip.valid_saved_state(tick)
            && self.qspi.ip.kernel_ratio() == self.qspi_ratio().ok().flatten()
            && self.qspi.devices.iter().all(|f| {
                f.wiring.valid()
                    && f.storage.len() == f.chip.capacity
                    && f.chip.validate_restored().is_ok()
            })
    }
    fn qspi_pins(&mut self) -> (&mut QuadSpi, Pins<'_>) {
        let q = &mut self.qspi;
        let pins = Pins {
            gpio: &self.gpio,
            devices: &mut q.devices,
            bank_two: q.ip.bank_two(),
        };
        (&mut q.ip, pins)
    }
    pub(super) fn mapped_qspi(&mut self, a: u32, n: usize) -> Option<u64> {
        let (ip, mut pins) = self.qspi_pins();
        ip.mapped_read(&mut pins, a.checked_sub(0x90000000)?, n)
    }
    pub(super) fn sync_qspi(&mut self) {
        let now = self.now;
        let (ip, mut pins) = self.qspi_pins();
        ip.sync(now, &mut pins);
        self.qspi_changed();
    }
    pub(crate) fn refresh_qspi(&mut self) {
        let reset = self.rcc.link_reset(GATE);
        let ratio = self.qspi_ratio().unwrap_or_else(|reason| {
            self.attention.set_unsupported_if_absent(|| reason.into());
            None
        });
        if !reset && ratio == self.qspi.ip.kernel_ratio() {
            return;
        }
        self.sync_qspi();
        if reset {
            self.qspi.reset()
        }
        self.qspi.ip.set_kernel_ratio(ratio);
        self.qspi_changed();
    }
    pub(super) fn qspi_changed(&mut self) {
        let due = self.qspi.ip.next_event();
        if due != self.qspi.due {
            self.qspi.due = due;
            self.refresh_link_deadline();
            self.deadline.set(None);
        }
        let flags = self.qspi.mdma_flags();
        if flags & 4 != 0 {
            self.mdma_request(22);
        }
        if flags & 2 != 0 {
            self.mdma_request(23);
        }
        self.qspi.lines_dirty = true;
        self.links_dirty = true;
        self.lines_dirty = true;
    }
    pub(super) fn access_qspi(&mut self, a: u32, n: usize, lanes: u32, value: Option<u32>) -> u32 {
        let now = self.now;
        let (ip, mut pins) = self.qspi_pins();
        ip.sync(now, &mut pins);
        let result = if let Some(mut v) = value {
            if a != DR {
                v = mimop_stm32_common::ip::merge(ip.read(a, n), v, lanes, !0)
            }
            ip.write(a, v, n, &mut pins);
            0
        } else {
            ip.read(a, n)
        };
        if a == DR || value.is_some() {
            self.qspi_changed()
        }
        if let Some(reason) = self.qspi.ip.unsupported() {
            self.attention
                .set_unsupported(format!("unsupported STM32H743 QUADSPI {reason}"));
        }
        result
    }
}
