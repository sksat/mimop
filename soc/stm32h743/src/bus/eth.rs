use super::*;
use crate::gpio::Pad;
pub use mimop::components::ethernet::{EthernetFrame, PushError};
use mimop::components::ethernet::{EthernetPort, Lan8742a};
use mimop::ethernet::LostFrames;
use mimop_stm32_common::ip::eth::{Eth, MacClocks, Memory, reg::*};
use serde::{Deserialize, Serialize};

pub const BASE: u32 = 0x4002_8000;
pub(crate) fn decode(address: u32) -> Option<u32> {
    let off = (address & !3).wrapping_sub(BASE);
    (off < 0x1400 && Eth::implemented(off)).then_some(off)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rmii {
    pub ref_clk: Pad,
    pub mdio: [Pad; 2],
    pub tx: [Pad; 3],
    pub rx: [Pad; 3],
}
impl Rmii {
    fn valid(self) -> bool {
        [self.ref_clk]
            .into_iter()
            .chain(self.mdio)
            .chain(self.tx)
            .chain(self.rx)
            .all(|(_, pin)| pin < 16)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Ethernet {
    mac: Eth,
    pads: Option<Rmii>,
    phy: Lan8742a,
    port: EthernetPort,
    gated: Option<Tick>,
}
impl Ethernet {
    pub(super) fn new(hz: u64) -> Self {
        Self {
            mac: Eth::new(hz, 1, false),
            pads: None,
            phy: Lan8742a::new(0, hz),
            port: EthernetPort::default(),
            gated: Some(Tick::ZERO),
        }
    }
    pub(super) fn valid(&self, now: Tick) -> bool {
        self.deadline().is_none_or(|due| due > now)
            && self.mac.valid()
            && self.phy.valid()
            && self.port.valid()
            && self.pads.is_none_or(Rmii::valid)
            && self.gated.is_none_or(|t| t <= now)
            && (self.pads.is_some() || !self.port.plugged())
    }
    /// The wire loses what is on it. A frame pushed later needs another call.
    pub(super) fn stop(&mut self, now: Tick) {
        self.phy.ref_clock(now);
        self.disconnect(now);
    }
    fn disconnect(&mut self, now: Tick) {
        self.mac.disconnect_wire(now, &mut self.port);
        self.port.discard_rx(now);
    }
    pub(super) fn skip_stopped(&mut self, now: Tick, delta: u64) {
        // Only for an enabled MAC: a gated one accounts for the whole interval on
        // ungate. The PHY keeps running from its own crystal.
        self.phy.ref_clock(now);
        self.mac.skip_gated_interval(delta);
    }
    pub(super) fn reset(&mut self, now: Tick, hz: u64) {
        self.stop(now);
        self.mac = Eth::new(hz, 1, false);
        self.gated = Some(now);
        self.phy.set_tick_rate(now, hz);
        self.phy.reset(now);
    }
    pub(super) fn poll_value(&self, off: u32) -> Option<u32> {
        self.mac.poll_value(off)
    }
    pub(super) fn enabled(&self) -> bool {
        self.gated.is_none()
    }
    pub(super) fn deadline(&self) -> Option<Tick> {
        if self.gated.is_some() {
            None
        } else {
            self.mac
                .next_event()
                .into_iter()
                .chain(self.phy.ref_clock_deadline())
                .min()
        }
    }
}

struct Fabric<'a> {
    flash: &'a FlashInterface,
    attention: &'a mut mimop::op_limits::BusAttention,
    banks: &'a mut [Box<[u8]>],
    gpio: &'a [GpioPort; 11],
    backup_enabled: bool,
    backup_writable: bool,
    pads: Option<Rmii>,
}
impl Fabric<'_> {
    fn window(&mut self, addr: u32, len: usize, write: bool) -> Result<(usize, usize), ()> {
        let (i, start) = m::window(addr, len as u32).ok_or(())?;
        match m::WINDOWS[i].0 {
            m::FLASH_BASE if !write && self.flash.readable(start, len) => (),
            m::FLASH_BASE => {
                self.attention.set_unsupported_if_absent(|| {
                    "unsupported: Ethernet FLASH write, busy or ECC error".into()
                });
                return Err(());
            }
            m::AXI_SRAM_BASE | m::SRAM1_BASE => (),
            m::BACKUP_SRAM_BASE if self.backup_enabled && (!write || self.backup_writable) => (),
            _ => return Err(()),
        }
        Ok((i, start))
    }
    fn routed(&self, pads: &[Pad]) -> bool {
        pads.iter()
            .all(|&(p, n)| Stm32h743Bus::pad_alternate(&self.gpio[p as usize], n, 11))
    }
}

// RM0433 §2.1 Table 3 p.104, §2.4 pp.136–137. ETH reaches backup RAM but neither TCM nor SRAM4.
impl Memory for Fabric<'_> {
    fn read(&mut self, addr: u32, data: &mut [u8]) -> Result<(), ()> {
        let (i, start) = self.window(addr, data.len(), false)?;
        data.copy_from_slice(&self.banks[i][start..start + data.len()]);
        Ok(())
    }
    fn write(&mut self, addr: u32, data: &[u8]) -> Result<(), ()> {
        let (i, start) = self.window(addr, data.len(), true)?;
        self.banks[i][start..start + data.len()].copy_from_slice(data);
        Ok(())
    }
    fn tx_connected(&self) -> bool {
        self.pads.is_some_and(|p| self.routed(&p.tx))
    }
    fn rx_connected(&self) -> bool {
        self.pads.is_some_and(|p| self.routed(&p.rx))
    }
    fn mdio_connected(&self) -> bool {
        self.pads.is_some_and(|p| self.routed(&p.mdio))
    }
}

impl Stm32h743Bus {
    fn eth_fabric(&mut self) -> (&mut Ethernet, Fabric<'_>) {
        let e = &mut *self.eth;
        let m = Fabric {
            flash: &self.flash_if,
            attention: &mut self.attention,
            banks: &mut self.memory[..],
            gpio: &self.gpio,
            pads: e.pads,
            backup_enabled: self.rcc.backup_enabled() && !self.rtc.sram_locked,
            backup_writable: self.pwr.backup_writable(),
        };
        (e, m)
    }
    pub fn attach_ethernet(&mut self, pads: Rmii, strap: u8) {
        assert!(pads.valid());
        self.eth.pads = Some(pads);
        self.eth.phy = Lan8742a::new(strap, self.rcc.clocks().cpu_hz.into());
        self.eth.phy.set_plugged(self.eth.port.plugged(), self.now);
        self.refresh_eth();
    }
    pub fn ethernet_pads(&self) -> Option<Rmii> {
        self.eth.pads
    }
    pub fn ethernet_link(&self) -> Option<mimop::ethernet::Link> {
        if !self.ethernet_plugged() {
            return None;
        }
        // Advance only a copy so observation cannot latch PHY events.
        let mut phy = self.eth.phy.clone();
        phy.link_up(self.now).then(|| mimop::ethernet::Link {
            mbps: phy.speed_mbps(self.now),
        })
    }
    pub fn ethernet_plugged(&self) -> bool {
        self.eth.port.plugged()
    }
    pub fn plug_ethernet(&mut self) {
        self.set_cable(true);
    }
    pub fn unplug_ethernet(&mut self) {
        self.set_cable(false);
    }
    fn set_cable(&mut self, on: bool) {
        if self.eth.pads.is_none() {
            return;
        }
        self.sync(self.now);
        if !on {
            self.eth.disconnect(self.now);
        }
        self.eth.port.set_plugged(on);
        self.eth.phy.set_plugged(on, self.now);
        self.refresh_eth();
    }
    pub fn push_ethernet_frame(&mut self, data: Vec<u8>) -> Result<(), PushError> {
        self.sync(self.now);
        self.eth.port.push(data)?;
        if self.power.deep() || !self.eth.enabled() {
            self.eth.stop(self.now);
        } else {
            self.sync_eth();
        }
        Ok(())
    }
    pub fn take_lost_frames(&mut self) -> Option<LostFrames> {
        self.eth.port.take_lost_frames()
    }
    pub fn take_ethernet_frames(&mut self) -> Vec<EthernetFrame> {
        self.eth.port.take_transcript()
    }

    pub(crate) fn take_eth_line_change(&mut self) -> bool {
        std::mem::take(&mut self.eth_line_dirty)
    }

    pub(crate) fn eth_line(&self) -> bool {
        self.eth.enabled() && self.eth.mac.irq_line()
    }

    pub(super) fn read_eth(&mut self, off: u32, lanes: u32) -> u32 {
        if let Some(value) = self.eth.poll_value(off) {
            return value;
        }
        self.eth_line_dirty = true;
        self.lines_dirty = true;
        self.eth.mac.read(off, lanes, self.now)
    }
    pub(super) fn write_eth(
        &mut self,
        off: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        self.deadline.set(None);
        self.eth_line_dirty = true;
        self.lines_dirty = true;
        let now = self.now;
        let (e, mut m) = self.eth_fabric();
        e.mac
            .write(off, value, lanes, now, &mut m, &mut e.port, &mut e.phy)
    }
    pub(super) fn sync_eth(&mut self) {
        let now = self.now;
        let (e, mut m) = self.eth_fabric();
        if let Err(reason) = e.mac.sync(now, &mut m, &mut e.port, &mut e.phy) {
            self.attention
                .set_unsupported_if_absent(|| format!("unsupported: {reason}"));
        }
        self.refresh_eth();
    }
    pub(crate) fn refresh_eth(&mut self) {
        let (clocks, reset, div) = self.rcc.eth_clocks(self.power == PowerState::Sleep);
        let off = !reset && clocks & 1 == 0;
        // Firmware that never clocks ETH still writes RCC and MODER. Only the
        // tick rate matters to a gated MAC, through the PHY's own timers.
        let rate_unchanged = self.eth.phy.tick_rate() == u64::from(self.rcc.clocks().cpu_hz);
        if off && self.eth.gated.is_some() && rate_unchanged {
            return;
        }
        let now = self.now;
        let hz = self.rcc.clocks().cpu_hz.into();
        let e = &mut *self.eth;
        self.deadline.set(None);
        self.eth_line_dirty = true;
        self.lines_dirty = true;
        if reset {
            e.mac.disconnect_wire(now, &mut e.port);
            e.mac.reset();
        }
        if reset || clocks & 1 == 0 {
            if e.gated.is_none() {
                e.stop(now);
                e.gated = Some(now);
            }
            e.phy.set_tick_rate(now, hz);
            return;
        }
        if self.power.deep() {
            return;
        }
        if let Some(since) = e.gated.take() {
            e.phy.set_tick_rate(now, hz);
            e.mac.skip_gated_interval(now.0 - since.0);
        }
        let pmcr = self.pmcr;
        let (e, mut m) = self.eth_fabric();
        let reference = e.phy.ref_clock(now)
            && (pmcr >> 21) & 7 == 4
            && e.pads.is_some_and(|p| m.routed(&[p.ref_clk]));
        let kernels = MacClocks {
            tx: reference && clocks & 2 != 0,
            rx: reference && clocks & 4 != 0,
        };
        if let Err(reason) =
            e.mac
                .set_clocks(now, hz, div, kernels, &mut m, &mut e.port, &mut e.phy)
        {
            self.attention
                .set_unsupported_if_absent(|| format!("unsupported: {reason}"));
        }
    }
    pub(crate) fn eth_snapshot(&self) -> crate::snapshot::EthSnapshot {
        let mut mac = self.eth.mac.clone();
        let mut read = |off| mac.read(off, !0, self.now);
        crate::snapshot::EthSnapshot {
            maccr: read(MACCR),
            macpfr: read(MACPFR),
            macmdioar: read(MACMDIOAR),
            macmdiodr: read(MACMDIODR),
            dmamr: read(DMAMR),
            dmacsr: read(DMACSR),
            dmacier: read(DMACIER),
            dmactxcr: read(DMACTXCR),
            dmacrxcr: read(DMACRXCR),
            mtlrxqdr: read(MTLRXQDR),
            next_event: self.eth.deadline(),
        }
    }
}
