use super::{GpioPort, PortId, Rcc, Stm32g071Bus, Tick};
use crate::{
    dma_map::{self, Serial},
    i2c::{self, I2cDeviceModel, I2cId, I2cPort},
    spi::{self, SpiDeviceModel, SpiId, SpiPort},
};
use Serial::*;
use essiun_core::state::RestoreState;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct SerialBuses {
    spi: [spi::Spi; 2],
    i2c: [i2c::I2c; 2],
    spi_ports: [SpiPort; 2],
    i2c_ports: [I2cPort; 2],
}

impl Serial {
    pub(super) fn enabled(self, rcc: &Rcc) -> bool {
        let (reg, bit) = match self {
            Spi(id) => id.gate(),
            I2c(id) => id.gate(),
        };
        rcc.gate(reg, bit)
    }
    fn data(self, tx: bool) -> u32 {
        match self {
            Spi(id) => id.base() + spi::reg::DR,
            I2c(id) => id.base() + if tx { i2c::reg::TXDR } else { i2c::reg::RXDR },
        }
    }
}
impl SerialBuses {
    pub(super) fn new() -> Self {
        Self {
            spi: SpiId::ALL.map(spi::Spi::new),
            i2c: Default::default(),
            spi_ports: Default::default(),
            i2c_ports: Default::default(),
        }
    }
    pub(super) fn valid(&self) -> bool {
        self.spi
            .iter()
            .zip(SpiId::ALL)
            .all(|(s, id)| s.instance() == id && s.validate_restored().is_ok())
            && self.i2c.iter().all(|i| i.validate_restored().is_ok())
            && self.i2c_ports.iter().all(|p| p.validate_restored().is_ok())
            && self.spi_ports.iter().all(|p| {
                p.devices()
                    .iter()
                    .all(|d| d.cs.is_none_or(|k| usize::from(k) < 16 * PortId::ALL.len()))
            })
    }
    pub(super) fn decode(base: u32) -> Option<Serial> {
        SpiId::ALL
            .into_iter()
            .find(|id| id.base() == base)
            .map(Spi)
            .or_else(|| I2cId::ALL.into_iter().find(|id| id.base() == base).map(I2c))
    }
    pub(super) fn events(&self) -> impl Iterator<Item = Tick> + '_ {
        self.spi
            .iter()
            .filter_map(spi::Spi::next_event)
            .chain(self.i2c.iter().filter_map(i2c::I2c::next_event))
    }
    pub(super) fn sync(&mut self, now: Tick) {
        for (s, p) in self.spi.iter_mut().zip(&mut self.spi_ports) {
            s.sync(now, p);
        }
        for (s, p) in self.i2c.iter_mut().zip(&mut self.i2c_ports) {
            s.sync(now, p);
        }
    }
    pub(super) fn clocks(&mut self, rcc: &Rcc, now: Tick) {
        let div = rcc.hclk_hz() / rcc.pclk_hz();
        for id in SpiId::ALL {
            let s = &mut self.spi[id.index()];
            let (reg, bit) = id.gate();
            if rcc.read(reg - 0x10) & (1 << bit) != 0 {
                s.reset();
            }
            s.set_apb_divider(div, now);
            s.set_clock_enabled(Spi(id).enabled(rcc), now);
        }
        for id in I2cId::ALL {
            let s = &mut self.i2c[id.index()];
            let (reg, bit) = id.gate();
            if rcc.read(reg - 0x10) & (1 << bit) != 0 {
                s.reset();
            }
            s.set_apb_divider(div, now);
            if id == I2cId::I2c1 {
                s.set_kernel_ratio(rcc.hclk_hz(), rcc.i2c1_kernel_hz());
            }
            s.set_clock_enabled(I2c(id).enabled(rcc), now);
        }
    }
    pub(super) fn inherit(&mut self, old: &mut Self, now: Tick) {
        old.sync(now);
        self.spi_ports = std::mem::take(&mut old.spi_ports);
        self.i2c_ports = std::mem::take(&mut old.i2c_ports);
    }
    pub(super) fn select(&mut self, gpio: &[GpioPort; 5], now: Tick) {
        for (s, p) in self.spi.iter_mut().zip(&mut self.spi_ports) {
            for i in 0..p.devices().len() {
                let d = &p.devices()[i];
                if let Some(key) = d.cs {
                    let high = gpio[usize::from(key / 16)].pad_levels() & (1 << (key % 16)) != 0;
                    if d.selected == high {
                        // A frame ending on the edge belongs to the old selection.
                        s.sync(now, p);
                        p.set_cs_level(key, high);
                    }
                }
            }
        }
    }
    pub(super) fn peek(&self, id: Serial, o: u32, lanes: u32, now: Tick) -> u32 {
        match id {
            Spi(id) => self.spi[id.index()].clone().read_lanes(o & !3, lanes, now),
            I2c(id) => self.i2c[id.index()].clone().read(o & !3, now),
        }
    }
}

impl Stm32g071Bus {
    /// Instance connection ignores AF routing. Only active-low CS samples a pad.
    pub fn attach_spi_device(
        &mut self,
        id: SpiId,
        model: SpiDeviceModel,
        cs: Option<(PortId, usize)>,
    ) -> usize {
        let key = cs.map(|(port, pin)| {
            assert!(pin < 16);
            (port.index() * 16 + pin) as u16
        });
        let i = self.serial.spi_ports[id.index()].attach(model, key);
        self.serial.select(&self.gpio, self.tick);
        i
    }
    pub fn spi_port(&self, id: SpiId) -> &SpiPort {
        &self.serial.spi_ports[id.index()]
    }
    /// Instance connection ignores SCL and SDA pad configuration.
    pub fn attach_i2c_device(&mut self, id: I2cId, model: I2cDeviceModel) -> usize {
        self.serial.i2c_ports[id.index()].attach(model)
    }
    pub fn i2c_port(&self, id: I2cId) -> &I2cPort {
        &self.serial.i2c_ports[id.index()]
    }
    pub(crate) fn serial_irqs(&self) -> impl Iterator<Item = (u8, bool)> + '_ {
        I2cId::ALL
            .into_iter()
            .map(|id| {
                (
                    id.irq(),
                    I2c(id).enabled(&self.rcc) && self.serial.i2c[id.index()].irq_line(),
                )
            })
            .chain(SpiId::ALL.into_iter().map(|id| {
                (
                    id.irq(),
                    Spi(id).enabled(&self.rcc) && self.serial.spi[id.index()].irq_line(),
                )
            }))
    }
    pub(super) fn serial_access(
        &mut self,
        id: Serial,
        o: u32,
        lanes: u32,
        value: Option<u32>,
    ) -> u32 {
        let now = self.tick;
        let o = o & !3;
        let enabled = id.enabled(&self.rcc);
        let reason = match id {
            Spi(id) => {
                let i = id.index();
                let s = &mut self.serial.spi[i];
                s.sync(now, &mut self.serial.spi_ports[i]);
                if !enabled {
                    return 0;
                }
                let Some(v) = value else {
                    return s.read_lanes(o, lanes, now);
                };
                s.write(o, v, lanes, now);
                s.unsupported()
            }
            I2c(id) => {
                let i = id.index();
                let s = &mut self.serial.i2c[i];
                s.sync(now, &mut self.serial.i2c_ports[i]);
                if !enabled {
                    return 0;
                }
                let Some(v) = value else {
                    return s.read(o, now);
                };
                s.write(o, v, lanes, now);
                s.unsupported()
            }
        };
        if let Some(reason) = reason {
            self.halt = Some(format!("unsupported STM32G071 {id:?} {reason}"));
        }
        0
    }
    pub(super) fn validate_mux(&mut self, ch: usize) {
        let Some(req) = self.dmamux.selected_request(ch) else {
            return;
        };
        if let Some((id, tx)) = dma_map::serial_request(req) {
            use essiun_st_ip::dma_channel::{bit::*, reg::*};
            let off = CHANNEL_BASE + CHANNEL_STRIDE * ch as u32;
            let ccr = self.dma.read(off);
            if self.dma.read(off + 8) != id.data(tx)
                || (ccr & DIR != 0) != tx
                || ccr & (MEM2MEM | PINC) != 0
            {
                self.halt = Some(format!(
                    "unsupported STM32G071 DMA address or direction for request {req}"
                ));
            }
        } else if req != 5 && dma_map::usart_request(req).is_none() {
            self.halt = Some(format!("unsupported STM32G071 DMAMUX request {req}"));
        }
    }
    pub(super) fn serial_dma(&self, id: Serial, tx: bool) -> bool {
        id.enabled(&self.rcc)
            && match id {
                Spi(id) => {
                    let s = &self.serial.spi[id.index()];
                    if tx {
                        s.tx_dma_request()
                    } else {
                        s.rx_dma_request()
                    }
                }
                I2c(id) => {
                    let s = &self.serial.i2c[id.index()];
                    if tx {
                        s.tx_dma_request()
                    } else {
                        s.rx_dma_request()
                    }
                }
            }
    }
}
