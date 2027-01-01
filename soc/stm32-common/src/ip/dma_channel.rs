//! Channel DMA IP (RM0444 DMA chapter). Request routing belongs to the SoC.
use crate::ip::merge;

/// DMA bus access failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaPortError;

/// Result of a newly enabled channel's configuration check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmaStart {
    /// The channel may be serviced.
    Valid,
    /// Reserved data width or circular memory-to-memory configuration.
    Unsupported(&'static str),
}

/// SoC integration bus. Channels are zero based; the SoC owns request routing.
pub trait ChannelDmaPort<const N: usize, const M: usize = 0> {
    /// A busy source holds the current item without raising TEIF or advancing NDTR.
    fn source_busy(&self, _address: u32) -> bool {
        false
    }
    fn ready(&self, d: usize, i: usize) -> bool {
        self.dma(d).serviceable(i, self.request(d, i)) && !self.source_busy(self.dma(d).source(i))
    }
    /// Controller register bank.
    fn dma(&self, controller: usize) -> &ChannelDma<N, M>;
    /// Mutable controller register bank.
    fn dma_mut(&mut self, controller: usize) -> &mut ChannelDma<N, M>;
    /// Clock gate state.
    fn controller_clocked(&self, controller: usize) -> bool;
    /// Routed peripheral request level.
    fn request(&self, controller: usize, channel: usize) -> bool;
    /// First register and number of beats addressed through TIMx_DMAR.
    fn timer_burst(&self, _address: u32) -> Option<(u32, u32)> {
        None
    }
    /// Check the current endpoints before either access has side effects.
    fn check_item(
        &mut self,
        _controller: usize,
        _channel: usize,
        _ccr: u32,
        _par: u32,
        _mar: u32,
    ) -> Result<(), DmaPortError> {
        Ok(())
    }
    /// Bus read of one item.
    fn read(&mut self, address: u32, width: usize) -> Result<u32, DmaPortError>;
    /// Bus write of one item.
    fn write(&mut self, address: u32, width: usize, value: u32) -> Result<(), DmaPortError>;
    /// Transfer one equal-width item.
    fn transfer(
        &mut self,
        source: u32,
        destination: u32,
        width: usize,
    ) -> Result<(), DmaPortError> {
        let value = self.read(source, width)?;
        self.write(destination, width, value)
    }
    /// Interrupt state changed.
    fn dma_irq_dirty(&mut self);
    /// The programmed item sequence completed.
    fn transfer_complete(&mut self, controller: usize, channel: usize);
    /// One item reached the destination.
    fn item_transferred(&mut self, _controller: usize, _channel: usize) {}
}

/// DMA register offsets.
pub mod reg {
    /// Interrupt status.
    pub const ISR: u32 = 0;
    /// Interrupt flag clear.
    pub const IFCR: u32 = 4;
    /// First channel control register.
    pub const CHANNEL_BASE: u32 = 8;
    /// Distance between channel banks.
    pub const CHANNEL_STRIDE: u32 = 20;
}
/// DMA control and status bits.
pub mod bit {
    /// Channel enable.
    pub const EN: u32 = 1;
    /// Transfer complete interrupt enable.
    pub const TCIE: u32 = 1 << 1;
    /// Half transfer interrupt enable.
    pub const HTIE: u32 = 1 << 2;
    /// Transfer error interrupt enable.
    pub const TEIE: u32 = 1 << 3;
    /// Memory to peripheral direction.
    pub const DIR: u32 = 1 << 4;
    /// Circular mode.
    pub const CIRC: u32 = 1 << 5;
    /// Peripheral increment.
    pub const PINC: u32 = 1 << 6;
    /// Memory increment.
    pub const MINC: u32 = 1 << 7;
    /// Memory to memory mode.
    pub const MEM2MEM: u32 = 1 << 14;
    /// RM0433 §16 double-buffer mode and current target.
    pub const DBM: u32 = 1 << 15;
    pub const CT: u32 = 1 << 16;
    /// Global status flag within a channel nibble.
    pub const GIF: u32 = 1;
    /// Transfer complete status flag within a channel nibble.
    pub const TCIF: u32 = 2;
    /// Half transfer status flag within a channel nibble.
    pub const HTIF: u32 = 4;
    /// Transfer error status flag within a channel nibble.
    pub const TEIF: u32 = 8;
}
use bit::*;
use reg::*;

const CCR_MASK: u32 = 0x7fff;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Channel {
    ccr: u32,
    ndtr: u32,
    par: u32,
    mar: u32,
    programmed: u32,
    poff: u32,
    moff: u32,
}
impl Channel {
    fn new() -> Self {
        Self {
            ccr: 0,
            ndtr: 0,
            par: 0,
            mar: 0,
            programmed: 0,
            poff: 0,
            moff: 0,
        }
    }
    fn start(&mut self) {
        self.programmed = self.ndtr;
        self.poff = 0;
        self.moff = 0;
    }
    fn pwidth(&self) -> usize {
        1usize << ((self.ccr >> 8) & 3).min(2)
    }
    fn mwidth(&self) -> usize {
        1usize << ((self.ccr >> 10) & 3).min(2)
    }
    fn paddr(&self) -> u32 {
        self.par.wrapping_add(self.poff)
    }
    fn valid_cursor(&self) -> bool {
        let Some(done) = self.programmed.checked_sub(self.ndtr) else {
            return false;
        };
        let increment = |bit, width: usize| if self.ccr & bit != 0 { width as u32 } else { 0 };
        self.programmed <= 0xffff
            && self.poff == done * increment(PINC, self.pwidth())
            && self.moff == done * increment(MINC, self.mwidth())
    }
    fn second_active(&self) -> bool {
        self.ccr & CT != 0
    }
    fn advance_p(&mut self) {
        if self.ccr & PINC != 0 {
            self.poff = self.poff.wrapping_add(self.pwidth() as u32)
        }
    }
    fn advance_m(&mut self) {
        if self.ccr & MINC != 0 {
            self.moff = self.moff.wrapping_add(self.mwidth() as u32)
        }
    }
}

/// M is the CM1AR bank length. Zero keeps the G0/L4 register and binary
/// state layouts unchanged. BDMA supplies one second address per channel.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(bound(
    serialize = "[u32; M]: serde::Serialize",
    deserialize = "[u32; M]: serde::Deserialize<'de>"
))]
pub struct ChannelDma<const N: usize, const M: usize = 0> {
    second: [u32; M],
    channels: Vec<Channel>,
    flags: u32,
}
impl<const N: usize, const M: usize> Default for ChannelDma<N, M> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize, const M: usize> ChannelDma<N, M> {
    /// Reset controller.
    pub fn new() -> Self {
        const {
            assert!(M == 0 || M == N);
        }
        Self {
            second: [0; M],
            channels: vec![Channel::new(); N],
            flags: 0,
        }
    }
    /// Read an architected register.
    pub fn read(&self, offset: u32) -> u32 {
        if offset == ISR {
            return self.flags;
        }
        if offset == IFCR {
            return 0;
        }
        let Some((i, r)) = Self::slot(offset) else {
            return 0;
        };
        let c = &self.channels[i];
        match r {
            0 => c.ccr,
            4 => c.ndtr,
            8 => c.par,
            12 => c.mar,
            16 => self.second[i],
            _ => 0,
        }
    }
    fn slot(offset: u32) -> Option<(usize, u32)> {
        if offset < CHANNEL_BASE {
            return None;
        }
        let d = offset - CHANNEL_BASE;
        let i = (d / CHANNEL_STRIDE) as usize;
        let r = d % CHANNEL_STRIDE;
        (i < N && (matches!(r, 0 | 4 | 8 | 12) || M != 0 && r == 16)).then_some((i, r))
    }
    /// Software writable register bits.
    pub fn writable_mask(offset: u32) -> u32 {
        if offset == IFCR {
            return if N >= 8 {
                u32::MAX
            } else {
                (1u32 << (N * 4)) - 1
            };
        }
        if offset < CHANNEL_BASE {
            return 0;
        }
        match (offset - CHANNEL_BASE) % CHANNEL_STRIDE {
            0 => CCR_MASK | if M != 0 { DBM | CT } else { 0 },
            16 if M != 0 => u32::MAX,
            4 => 0xffff,
            8 | 12 => u32::MAX,
            _ => 0,
        }
    }
    /// Write with byte lane mask; returns the channel newly enabled.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> Option<usize> {
        if offset == IFCR {
            let bits = value & lanes;
            for i in 0..N.min(8) {
                let shift = i * 4;
                let clear = (bits >> shift) & 15;
                self.flags &= !((if clear & 1 != 0 { 15 } else { clear }) << shift);
                if (self.flags >> shift) & (TCIF | HTIF | TEIF) == 0 {
                    self.flags &= !(GIF << shift);
                }
            }
            return None;
        }
        let (i, r) = Self::slot(offset)?;
        let te_blocked = (self.flags >> (i * 4)) & TEIF != 0;
        let c = &mut self.channels[i];
        let enabled = c.ccr & EN != 0;
        match r {
            0 => {
                let mask = if enabled {
                    EN | TCIE | HTIE | TEIE
                } else {
                    Self::writable_mask(offset)
                };
                c.ccr = merge(
                    c.ccr,
                    value,
                    lanes,
                    if te_blocked { mask & !EN } else { mask },
                );
                if !enabled && c.ccr & EN != 0 {
                    c.start();
                    return Some(i);
                }
            }
            4 if !enabled => c.ndtr = merge(c.ndtr, value, lanes, 0xffff),
            8 if !enabled => c.par = merge(c.par, value, lanes, u32::MAX),
            // RM0433 §16.3 permits changing only the inactive target on the fly.
            12 if !enabled || (c.ccr & DBM != 0 && c.second_active()) => {
                c.mar = merge(c.mar, value, lanes, u32::MAX)
            }
            16 if !enabled || c.ccr & (DBM | CT) == DBM => {
                let a = &mut self.second[i];
                *a = merge(*a, value, lanes, u32::MAX);
            }
            _ => {}
        }
        None
    }
    fn set_flag(&mut self, i: usize, flag: u32) {
        self.flags |= (flag | GIF) << (i * 4)
    }
    /// IRQ level for a channel, for shared SoC interrupt lines.
    pub fn irq(&self, i: usize) -> bool {
        let f = (self.flags >> (i * 4)) & 15;
        let c = self.channels[i].ccr;
        f & TCIF != 0 && c & TCIE != 0
            || f & HTIF != 0 && c & HTIE != 0
            || f & TEIF != 0 && c & TEIE != 0
    }
    /// A channel can consume a peripheral request or a memory-to-memory slot.
    pub fn serviceable(&self, i: usize, request: bool) -> bool {
        let c = &self.channels[i];
        c.ccr & EN != 0 && c.ndtr != 0 && (c.ccr & MEM2MEM != 0 || request)
    }
    pub fn source(&self, i: usize) -> u32 {
        let c = &self.channels[i];
        if c.ccr & DIR == 0 {
            c.paddr()
        } else {
            let base = if c.second_active() {
                self.second[i]
            } else {
                c.mar
            };
            base.wrapping_add(c.moff)
        }
    }
    /// Validate deserialized channel state before service.
    pub fn valid_saved_state(&self) -> bool {
        (M == 0 || M == N)
            && N <= 8
            && self.channels.len() == N
            && (N == 8 || self.flags >> (N * 4) == 0)
            && (0..N).all(|i| {
                let flags = (self.flags >> (i * 4)) & 15;
                let c = &self.channels[i];
                if M != 0 && c.ccr & EN != 0 && (flags & TEIF != 0 || !c.valid_cursor()) {
                    return false;
                }
                (flags & GIF != 0) == (flags & (TCIF | HTIF | TEIF) != 0)
            })
            && self.channels.iter().all(|c| {
                c.ccr & !Self::writable_mask(CHANNEL_BASE) == 0
                    && c.ndtr <= 0xffff
                    && c.programmed <= 0xffff
                    && c.poff <= 0xffff * 4
                    && c.moff <= 0xffff * 4
                    && (c.ccr & EN == 0 || c.ndtr <= c.programmed)
            })
    }
}

impl<const N: usize, const M: usize> mimop::state::RestoreState for ChannelDma<N, M> {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "ChannelDma state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}

/// SoC integration: check a newly enabled channel before accepting service.
pub fn validate_start<const N: usize, const M: usize>(
    port: &impl ChannelDmaPort<N, M>,
    controller: usize,
    channel: usize,
) -> DmaStart {
    let d = port.dma(controller);
    let c = &d.channels[channel];
    if (c.ccr >> 8) & 3 == 3 || (c.ccr >> 10) & 3 == 3 {
        return DmaStart::Unsupported("DMA reserved data width");
    }
    if c.ccr & (DBM | CIRC) == DBM {
        return DmaStart::Unsupported("BDMA double buffer requires CIRC");
    }
    if c.ccr & (CIRC | DBM) != 0 && c.ccr & MEM2MEM != 0 {
        return DmaStart::Unsupported("DMA circular memory-to-memory");
    }
    DmaStart::Valid
}

/// SoC integration: one service call moves at most one peripheral item per eligible channel.
/// MEM2MEM moves one item per call without a request; repeated calls provide deterministic pacing.
pub fn service<const N: usize, const M: usize>(
    port: &mut impl ChannelDmaPort<N, M>,
    controller: usize,
) {
    if !port.controller_clocked(controller) {
        return;
    }
    // RM0444 arbitration: higher PL wins, then lower channel number.
    for priority in (0..4).rev() {
        for i in 0..N {
            let c = &port.dma(controller).channels[i];
            if (c.ccr >> 12) & 3 != priority {
                continue;
            }
            if !port.ready(controller, i) {
                continue;
            }
            let par = c.paddr();
            let burst = if c.ccr & MEM2MEM == 0 && par & 0xff == 0x4c {
                port.timer_burst(par)
            } else {
                None
            };
            let (base, beats) = burst.unwrap_or((par, 1));
            for beat in 0..beats {
                let c = &port.dma(controller).channels[i];
                if c.ccr & EN == 0 || c.ndtr == 0 {
                    break;
                }
                let result = transfer_item(port, controller, i, base.wrapping_add(4 * beat));
                if result.is_err() {
                    let d = port.dma_mut(controller);
                    d.channels[i].ccr &= !EN;
                    d.set_flag(i, TEIF);
                    port.dma_irq_dirty();
                    continue;
                }
                let d = port.dma_mut(controller);
                let c = &mut d.channels[i];
                // A peripheral write can reset the controller itself via RCC.
                if c.ccr & EN == 0 {
                    continue;
                }
                c.ndtr -= 1;
                let half = c.programmed >= 2 && c.ndtr == c.programmed / 2;
                let complete = c.ndtr == 0;
                if complete && c.ccr & (CIRC | DBM) != 0 && c.ccr & MEM2MEM == 0 {
                    if c.ccr & DBM != 0 {
                        c.ccr ^= CT;
                    }
                    c.ndtr = c.programmed;
                    c.poff = 0;
                    c.moff = 0
                }
                if half {
                    d.set_flag(i, HTIF)
                }
                if complete {
                    d.set_flag(i, TCIF)
                }
                port.item_transferred(controller, i);
                if complete {
                    port.transfer_complete(controller, i)
                }
                if half || complete {
                    port.dma_irq_dirty()
                }
            }
        }
    }
}

fn transfer_item<const N: usize, const M: usize>(
    port: &mut impl ChannelDmaPort<N, M>,
    controller: usize,
    i: usize,
    paddr: u32,
) -> Result<(), DmaPortError> {
    let c = &port.dma(controller).channels[i];
    let (pwidth, mwidth, maddr, ccr) = (
        c.pwidth(),
        c.mwidth(),
        if c.second_active() {
            port.dma(controller).second[i]
        } else {
            c.mar
        }
        .wrapping_add(c.moff),
        c.ccr,
    );
    port.check_item(controller, i, ccr, paddr, maddr)?;
    // RM0444 DMA data-width conversion table: each request reads one source item;
    // a wider destination is zero extended and a narrower one keeps low bits.
    if ccr & DIR == 0 {
        if pwidth == mwidth {
            port.transfer(paddr, maddr, pwidth)?
        } else {
            let value = port.read(paddr, pwidth)?;
            port.write(maddr, mwidth, value)?
        }
    } else if pwidth == mwidth {
        port.transfer(maddr, paddr, mwidth)?
    } else {
        let value = port.read(maddr, mwidth)?;
        port.write(paddr, pwidth, value)?
    }
    let c = &mut port.dma_mut(controller).channels[i];
    if c.ccr & EN != 0 {
        c.advance_p();
        c.advance_m();
    }
    Ok(())
}
