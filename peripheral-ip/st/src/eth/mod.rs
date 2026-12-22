//! STM32H7 single-channel Ethernet (RM0433 Rev 9, chapter 58).
//! Sync before reads and external link changes, and after enqueueing host frames.
//! DMA bus transfers are instantaneous. Only the wire and hardware timers cost time.

mod checksum;
mod dma;
mod filter;
mod interrupts;
mod mdio;
mod mmio;
pub mod reg;

pub use dma::Memory;
use dma::{Ring, Transmit};
use essiun_core::time::Tick;
use essiun_peripheral_ip::ethernet::{EthernetFrame, EthernetPort, Lan8742a};
use filter::Packet;
use interrupts::RI;
use reg::*;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Eth {
    r: Registers,
    hz: u64,
    div: u64,
    ready: bool,
    swr: Option<Tick>,
    paused_reset: u32,
    mdio: Option<Tick>,
    watchdog: Option<Tick>,
    counters: Option<Tick>,
    repeat: u32,
    rings: [Ring; 2],
    tx: Transmit,
    rx: Option<EthernetFrame>,
    fifo: VecDeque<Packet>,
}

fn scale(n: u64, num: u64, den: u64) -> u64 {
    (u128::from(n) * u128::from(num))
        .div_ceil(u128::from(den))
        .min(u128::from(u64::MAX)) as u64
}

impl Eth {
    pub fn new(tick_hz: u64, ticks_per_hclk: u64, clocks_ready: bool) -> Self {
        assert!(tick_hz != 0 && ticks_per_hclk != 0);
        Self {
            r: Registers::default(),
            hz: tick_hz,
            div: ticks_per_hclk,
            ready: clocks_ready,
            swr: None,
            paused_reset: 0,
            mdio: None,
            watchdog: None,
            counters: None,
            repeat: 0,
            rings: [Ring::default(); 2],
            tx: Transmit::default(),
            rx: None,
            fifo: VecDeque::new(),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.hz, self.div, self.ready);
    }

    pub fn valid(&self) -> bool {
        self.hz != 0
            && self.div != 0
            && (self.r[DMAMR] & 1 != 0) == (self.swr.is_some() || self.paused_reset != 0)
            && (self.r[MACMDIOAR] & 1 != 0) == self.mdio.is_some()
            && self.tx.data.len() <= 32767
            && self
                .tx
                .end
                .is_none_or(|end| self.tx.descriptor.is_some() && self.tx.start <= end)
            && self
                .rx
                .as_ref()
                .is_none_or(|f| f.start <= f.end && (60..=1518).contains(&f.data.len()))
            && self
                .fifo
                .iter()
                .all(|p| p.used < p.data.len() && p.data.len() <= 2048)
            && self.fifo_size() <= 2048
            && self.rings.iter().all(Ring::valid)
            && self.r.valid()
            && self.paused_reset <= 4
            && (self.swr.is_none() || self.ready)
            && (self.paused_reset == 0 || !self.ready)
            && self.repeat & !(self.r[DMACSR] & 0x41) == 0
    }

    fn after(&self, now: Tick, cycles: u32) -> Tick {
        Tick(now.0.saturating_add(self.div.saturating_mul(cycles.into())))
    }

    fn speed(&self) -> u16 {
        if self.r[MACCR] & 0x4000 != 0 { 100 } else { 10 }
    }

    fn wire_end(&self, now: Tick, len: usize, speed: u16) -> Tick {
        let bits = (8 + len as u64 + 4 + 12) * 8;
        Tick(
            now.0
                .saturating_add(scale(bits, self.hz, u64::from(speed) * 1_000_000)),
        )
    }

    pub fn next_event(&self) -> Option<Tick> {
        [
            self.swr,
            self.mdio,
            self.watchdog,
            self.counters,
            self.tx.end,
            self.rx.as_ref().map(|f| f.end),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn set_clocks(
        &mut self,
        now: Tick,
        tick_hz: u64,
        ticks_per_hclk: u64,
        clocks_ready: bool,
        m: &mut impl Memory,
        port: &mut EthernetPort,
        phy: &mut Lan8742a,
    ) -> Result<(), &'static str> {
        assert!(tick_hz != 0 && ticks_per_hclk != 0);
        self.sync(now, m, port, phy)?;
        let rescale =
            |due: &mut Tick, num, den| due.0 = now.0.saturating_add(scale(due.0 - now.0, num, den));
        for due in [
            &mut self.mdio,
            &mut self.watchdog,
            &mut self.counters,
            &mut self.swr,
        ]
        .into_iter()
        .flatten()
        {
            rescale(due, ticks_per_hclk, self.div);
        }
        if let Some(due) = &mut self.tx.end {
            rescale(due, tick_hz, self.hz);
        }
        if let Some(rx) = &mut self.rx {
            rescale(&mut rx.end, tick_hz, self.hz);
        }
        if tick_hz != self.hz {
            phy.set_tick_rate(now, tick_hz);
        }
        self.hz = tick_hz;
        self.div = ticks_per_hclk;
        self.ready = clocks_ready;
        if !self.ready
            && let Some(end) = self.swr.take()
        {
            self.paused_reset = (end.0 - now.0).div_ceil(self.div) as u32;
        }
        if self.ready && self.paused_reset != 0 {
            self.swr = Some(self.after(now, self.paused_reset));
            self.paused_reset = 0;
        }
        self.fetch(now, m)
    }

    fn host(&mut self, now: Tick, port: &mut EthernetPort, phy: &mut Lan8742a) {
        if self.rx.is_none()
            && let Some(data) = port.take_rx()
        {
            let speed = match phy.speed_mbps(now) {
                0 => self.speed(),
                n => n,
            };
            self.rx = Some(EthernetFrame {
                start: now,
                end: self.wire_end(now, data.len(), speed),
                data,
            });
        }
    }

    fn transmit(
        &mut self,
        t: Tick,
        m: &mut impl Memory,
        port: &mut EthernetPort,
        phy: &mut Lan8742a,
    ) -> Result<(), &'static str> {
        let data = std::mem::take(&mut self.tx.data);
        let fcs = self.tx.fcs;
        let start = self.tx.start;
        // RM0433 §58.5.8 p.2843. MAC loopback still drives the PHY. A mismatch loses
        // the frame on the medium without preventing DMA completion.
        let external = self.ready
            && !phy.isolated(t)
            && phy.speed_mbps(t) == self.tx.speed
            && phy.full_duplex(t);
        let local = self.ready && self.r[MACCR] & 0x1000 != 0 || external && phy.loopback(t);
        let good = checksum::crc(&data) == fcs;
        let send = good && external && !phy.loopback(t) && phy.link_up(t);
        self.finish_tx(m, false);
        if good {
            self.count(TX_PACKET_COUNT_GOOD);
        }
        if local {
            self.receive(t, data.clone(), fcs, m);
        }
        if send {
            port.record_tx(EthernetFrame {
                start,
                end: t,
                data,
            });
        }
        self.fetch(t, m)
    }

    pub fn sync(
        &mut self,
        now: Tick,
        m: &mut impl Memory,
        port: &mut EthernetPort,
        phy: &mut Lan8742a,
    ) -> Result<(), &'static str> {
        while let Some(t) = self.next_event().filter(|t| *t <= now) {
            if self.swr == Some(t) {
                self.swr = None;
                self.r[DMAMR] = 0;
            }
            if self.counters == Some(t) {
                self.counters = None;
                self.r[MMC_CONTROL] &= !1;
            }
            if self.mdio == Some(t) {
                self.finish_mdio(t, phy)?;
            }
            if self.watchdog == Some(t) {
                self.signal(RI);
            }
            if self.tx.end == Some(t) {
                self.transmit(t, m, port, phy)?;
            }
            if self.rx.as_ref().is_some_and(|f| f.end == t) {
                let data = self.rx.take().unwrap().data;
                if self.ready
                    && port.plugged()
                    && phy.link_up(t)
                    && !phy.isolated(t)
                    && !phy.loopback(t)
                    && phy.speed_mbps(t) == self.speed()
                    && phy.full_duplex(t) == (self.r[MACCR] & 0x2000 != 0)
                {
                    let fcs = checksum::crc(&data);
                    self.receive(t, data, fcs, m);
                }
                self.host(t, port, phy);
            }
        }
        self.host(now, port, phy);
        Ok(())
    }
}
