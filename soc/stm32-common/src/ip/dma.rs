//! ST stream DMA controller IP (RM0383 §9); request routing is SoC glue behind `DmaPort`.
use crate::ip::merge;

/// A DMA item could not be transferred through the SoC bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaPortError;

/// SoC integration: bus services for the DMA engine; controller and stream indices must be valid.
pub trait DmaPort {
    fn source_busy(&self, _address: u32) -> bool {
        false
    }
    /// RM0383 restricts M2M to DMA2. RM0433 §15.3 permits both controllers.
    const DMA1_M2M: bool = false;
    /// Read one FIFO input transaction.
    fn read_beat(&mut self, address: u32, width: usize) -> Result<u32, DmaPortError>;
    /// Write one FIFO output transaction.
    fn write_beat(&mut self, address: u32, width: usize, value: u32) -> Result<(), DmaPortError>;
    /// Stop on configurations with no observable DMA error flag.
    fn diagnostic(&mut self, reason: &'static str);
    /// Whether a memory endpoint is reachable through this chip's bus matrix.
    fn memory_accessible(&mut self, _address: u32, _width: usize, _write: bool) -> bool {
        true
    }
    /// Return the indexed controller for register inspection.
    fn dma(&self, controller: usize) -> &Dma;
    /// Return the indexed controller for stream state changes.
    fn dma_mut(&mut self, controller: usize) -> &mut Dma;
    /// Report whether the indexed controller may service requests.
    fn controller_clocked(&self, controller: usize) -> bool;
    fn service_order(&self, controller: usize) -> u32 {
        service_order(self.dma(controller))
    }
    /// Timer lines are pulses and do not constrain the peripheral address.
    fn timer_request(&self, controller: usize, stream: usize) -> Option<bool>;
    /// First register and number of beats addressed through TIMx_DMAR.
    fn timer_burst(&self, address: u32) -> Option<(u32, u32)>;
    /// Beats accepted by a peripheral that advances its own register pointer.
    fn fixed_write_beats(&self, _address: u32) -> u32 {
        1
    }
    /// Expire timer pulses after both controllers sample them.
    fn clear_timer_requests(&mut self);
    /// Resolve the peripheral data register for a routed request, if supported.
    fn request_register(
        &self,
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<u32>;
    /// Report the routed request's level, or None for an unsupported route.
    fn request(
        &self,
        controller: usize,
        stream: usize,
        channel: u32,
        direction: u32,
    ) -> Option<bool>;
    /// Consume one request after a successful transfer.
    fn acknowledge(&mut self, _controller: usize, _stream: usize) {}
    /// Transfer one item; return an error when either bus access fails.
    fn transfer(
        &mut self,
        controller: usize,
        stream: usize,
        source: u32,
        destination: u32,
        width: usize,
    ) -> Result<(), DmaPortError>;
    /// Mark DMA interrupt state dirty after a stream flag changes.
    fn dma_irq_dirty(&mut self, controller: usize, stream: usize);
    /// Notify the SoC when a stream finishes an item sequence.
    fn transfer_complete(&mut self, controller: usize, stream: usize);
}

/// SoC integration: one DMA stream enable attempt and its validation outcome.
pub enum DmaStart {
    /// The stream may begin servicing requests.
    Valid,
    /// The caller must clear EN because old interrupt flags remain.
    StaleFlags,
    /// The caller must record the unsupported configuration.
    Unsupported(String),
}

/// SoC integration: validate a stream after EN is requested; indices must address an existing stream.
pub fn validate_start<P: DmaPort>(port: &mut P, controller: usize, stream: usize) -> DmaStart {
    if port.dma(controller).stream_flags(stream) & !bit::HTIF != 0 {
        // stm32f4xx-hal Transfer::next_transfer clears only TCIF before
        // re-enabling and runs on silicon. HTIF sets at halfway even with
        // HTIE=0, so stale HTIF cannot block EN. RM0383 §9.3.17 still says
        // to clear flags before restarting.
        return DmaStart::StaleFlags;
    }
    let s = &mut port.dma_mut(controller).streams[stream];
    if s.direction() == 2 {
        // RM0383 §9.5.10: memory-to-memory always uses FIFO mode.
        s.fcr |= bit::FCR_DMDIS;
        s.cr &= !CR_PFCTRL;
    } else if s.fcr & bit::FCR_DMDIS == 0 {
        // RM0383 §9.5.5: direct mode derives memory size and disables bursts.
        s.cr = (s.cr & !(3 << 13 | bit::CR_PBURST | bit::CR_MBURST)) | (((s.cr >> 11) & 3) << 13);
    }
    if s.fcr & FCR_DMDIS == 0 || s.cr & CR_PBURST != 0 {
        s.cr &= !CR_PINCOS;
    }
    if s.cr & CR_DBM != 0 {
        s.cr |= CR_CIRC;
    } else if s.cr & CR_PFCTRL != 0 {
        s.cr &= !CR_CIRC;
    }
    let dma = port.dma(controller);
    let s = &dma.streams[stream];
    let cr = s.cr;
    let reason = if s.direction() == 3 {
        Some("unsupported: DMA reserved direction")
    } else if cr & CR_PFCTRL != 0 && cr & (CR_DBM | CR_CIRC) != 0 {
        Some("unsupported: circular DMA PFCTRL")
    } else if s.memory_size().is_none() || s.peripheral_size().is_none() {
        Some("unsupported: DMA reserved data width")
    } else if burst(cr >> 21) * s.peripheral_size().unwrap() > 16
        || (burst(cr >> 21) * s.peripheral_size().unwrap() == 16 && s.threshold() == 12)
    {
        Some("unsupported: DMA peripheral burst exceeds FIFO capacity or incompatible threshold")
    } else if s.direction() == 2 && controller == 0 && !P::DMA1_M2M {
        Some("unsupported: DMA1 memory-to-memory")
    } else if s.direction() == 2 && cr & (bit::CR_CIRC | bit::CR_DBM) != 0 {
        Some("unsupported: DMA circular memory-to-memory")
    } else {
        None
    };
    if let Some(reason) = reason {
        return DmaStart::Unsupported(reason.into());
    }
    if s.direction() != 2
        && port.timer_request(controller, stream).is_none()
        && port
            .request_register(controller, stream, s.channel(), s.direction())
            .is_none()
    {
        return DmaStart::Unsupported(format!(
            "unsupported: DMA{} stream {} channel {} request",
            controller + 1,
            stream,
            s.channel()
        ));
    }
    if !s
        .threshold()
        .is_multiple_of(burst(cr >> 23) * s.memory_size().unwrap())
    {
        port.dma_mut(controller).set_flag(stream, FEIF);
        return DmaStart::StaleFlags;
    }
    if s.direction() == 1 && preload(port, controller, stream).is_err() {
        port.dma_mut(controller).set_flag(stream, TEIF);
        return DmaStart::StaleFlags;
    }
    DmaStart::Valid
}

fn burst(field: u32) -> usize {
    [1, 4, 8, 16][(field & 3) as usize]
}

impl Stream {
    fn threshold(&self) -> usize {
        ((self.fcr & FCR_FTH) as usize + 1) * 4
    }
    fn push(&mut self, value: u32, size: usize) {
        let start = self.level as usize;
        self.fifo[start..start + size].copy_from_slice(&value.to_le_bytes()[..size]);
        self.level += size as u8;
    }
    fn pop(&mut self, size: usize) -> u32 {
        let mut bytes = [0; 4];
        let count = size.min(self.level as usize);
        bytes[..count].copy_from_slice(&self.fifo[..count]);
        self.fifo.copy_within(count.., 0);
        self.level -= count as u8;
        u32::from_le_bytes(bytes)
    }
    fn memory(&self) -> u32 {
        self.active_memory().wrapping_add(self.memory_offset)
    }
    fn advance_memory(&mut self, size: usize) {
        if self.cr & CR_MINC != 0 {
            self.memory_offset += size as u32;
        }
    }
}

fn check_boundary(port: &mut impl DmaPort, address: u32, bytes: usize) -> Result<(), DmaPortError> {
    if (address & 1023) as usize + bytes > 1024 {
        port.diagnostic("DMA burst crosses 1 KiB AHB boundary");
        return Err(DmaPortError);
    }
    Ok(())
}

// Direct mode holds one item while waiting for the peripheral (RM0433 §15.3.14).
fn preload(port: &mut impl DmaPort, c: usize, i: usize) -> Result<(), DmaPortError> {
    let s = &port.dma(c).streams[i];
    if !s.enabled() || s.ndtr == 0 || port.source_busy(s.memory()) {
        return Ok(());
    }
    if s.fcr & FCR_DMDIS != 0 {
        return memory_fifo(port, c, i, false);
    }
    let width = s.peripheral_size().ok_or(DmaPortError)?;
    let a = s.memory();
    if !port.memory_accessible(a, width, false) {
        return Err(DmaPortError);
    }
    let value = port.read_beat(a, width)?;
    let s = &mut port.dma_mut(c).streams[i];
    s.fifo[..4].copy_from_slice(&value.to_le_bytes());
    s.level = width as u8;
    Ok(())
}

fn memory_fifo(
    port: &mut impl DmaPort,
    c: usize,
    i: usize,
    flush: bool,
) -> Result<(), DmaPortError> {
    let s = &port.dma(c).streams[i];
    let tx = s.direction() == 1;
    let width = s.memory_size().ok_or(DmaPortError)?;
    let available = s.level as usize;
    let remaining = s.ndtr as usize * s.peripheral_size().ok_or(DmaPortError)?;
    let count = if tx {
        if available > 16 - s.threshold() {
            return Ok(());
        }
        remaining.min(16).saturating_sub(available).div_ceil(width)
    } else {
        if !flush && available < s.threshold() {
            return Ok(());
        }
        available.div_ceil(width)
    };
    let beats = burst(s.cr >> 23);
    for n in 0..count {
        let s = &port.dma(c).streams[i];
        let addr = s.memory();
        if beats > 1
            && s.cr & CR_MINC != 0
            && n % beats == 0
            && count - n >= beats
            && check_boundary(port, addr, width * beats).is_err()
        {
            port.dma_mut(c).streams[i].cr &= !CR_EN;
            return Err(DmaPortError);
        }
        if !port.memory_accessible(addr, width, !tx) {
            return Err(DmaPortError);
        }
        if tx {
            let v = port.read_beat(addr, width)?;
            port.dma_mut(c).streams[i].push(v, width);
        } else {
            let v = port.dma_mut(c).streams[i].pop(width);
            port.write_beat(addr, width, v)?;
        }
        port.dma_mut(c).streams[i].advance_memory(width);
    }
    Ok(())
}

/// Finish a software disable before the CPU observes TCIF (RM0433 §15.3.16).
pub fn suspend(port: &mut impl DmaPort, c: usize, i: usize) {
    let s = &port.dma(c).streams[i];
    if s.level != 0 && s.direction() != 1 && memory_fifo(port, c, i, true).is_err() {
        port.dma_mut(c).set_flag(i, TEIF);
    }
    port.dma_mut(c).streams[i].level = 0;
}

fn fifo_item(
    port: &mut impl DmaPort,
    c: usize,
    i: usize,
    par: u32,
    size: usize,
) -> Result<(), DmaPortError> {
    let s = &port.dma(c).streams[i];
    if s.direction() == 1 {
        if !port.source_busy(s.memory()) {
            memory_fifo(port, c, i, false)?;
        }
        let s = &mut port.dma_mut(c).streams[i];
        if (s.level as usize) < size {
            return Err(DmaPortError);
        }
        let v = s.pop(size);
        port.write_beat(par, size, v)
    } else {
        if s.direction() == 2 && !port.memory_accessible(par, size, false) {
            return Err(DmaPortError);
        }
        let v = port.read_beat(par, size)?;
        let s = &mut port.dma_mut(c).streams[i];
        if s.level as usize + size > 16 {
            return Err(DmaPortError);
        }
        s.push(v, size);
        let last = s.ndtr == 1;
        memory_fifo(port, c, i, last)
    }
}

/// Encode PL first and stream index second so trailing_zeros selects the winner.
pub fn service_order(dma: &Dma) -> u32 {
    let mut order = 0u32;
    let streams = &dma.streams;
    for (i, s) in streams.iter().enumerate() {
        if s.enabled() {
            order |= 1 << (i + 8 * (3 - ((s.cr >> 16) & 3) as usize));
        }
    }
    order
}

/// SoC integration: service active requests until no stream progresses; the caller prevents reentry.
pub fn service(port: &mut impl DmaPort) {
    service_requests(port, None);
}

/// A peripheral asserts LAST together with its final single or burst request.
/// The SoC supplies the stream selected by its request router (RM0433 §15.3.17).
pub fn last_request(port: &mut impl DmaPort, c: usize, i: usize, burst: bool) {
    if c < 2 && i < 8 && port.dma(c).streams[i].cr & CR_PFCTRL != 0 {
        service_requests(port, Some((c, i, burst)));
    }
}

#[inline(always)]
fn service_requests(port: &mut impl DmaPort, last: Option<(usize, usize, bool)>) {
    // Timer pulses expire after the first pass. One pass can expose a new TXE request when DR starts shifting.
    let mut reloads = [0u8; 16];
    loop {
        let mut progressed = false;
        for controller in 0..2 {
            if !port.controller_clocked(controller) {
                continue;
            }
            let mut order = if let Some((c, i, _)) = last {
                if controller != c {
                    continue;
                }
                1 << i
            } else {
                port.service_order(controller)
            };
            while order != 0 {
                let stream = order.trailing_zeros() as usize & 7;
                order &= order - 1;
                let s = &port.dma(controller).streams[stream];
                if !s.enabled() || s.ndtr == 0 {
                    continue;
                }
                let dir = s.direction();
                let requested = last.is_some()
                    || dir == 2
                    || port
                        .timer_request(controller, stream)
                        .or_else(|| port.request(controller, stream, s.channel(), dir))
                        == Some(true);
                if !requested {
                    continue;
                }
                let par = s.par.wrapping_add(s.peripheral_offset);
                let window = if last.is_none() && dir != 2 && par & 0xff == 0x4c {
                    port.timer_burst(par).map(|(base, beats)| (base, beats, 4))
                } else if dir == 1 {
                    Some((par, port.fixed_write_beats(par), 0)).filter(|w| w.1 > 1)
                } else {
                    None
                };
                let pb = burst(s.cr >> 21) as u32;
                let len = match last {
                    Some((_, _, false)) => 1,
                    Some((_, _, true)) => pb.min(s.ndtr),
                    None if s.ndtr >= pb => pb,
                    None => 1,
                };
                let (base, beats) = window.map_or((par, len), |(base, beats, _)| (base, beats));
                let stride = if s.cr & CR_PINC == 0 {
                    0
                } else if s.cr & CR_PINCOS != 0 {
                    4
                } else {
                    s.peripheral_size().unwrap_or(1) as u32
                };
                if window.is_none()
                    && len > 1
                    && check_boundary(port, par, (len * stride) as usize).is_err()
                {
                    port.dma_mut(controller).streams[stream].cr &= !CR_EN;
                    continue;
                }
                for beat in 0..beats {
                    let s = &port.dma(controller).streams[stream];
                    if !s.enabled() || s.ndtr == 0 {
                        break;
                    }
                    let size = s.peripheral_size().unwrap_or(1);
                    let peripheral = if let Some((_, _, step)) = window {
                        base.wrapping_add(step * beat)
                    } else {
                        s.par.wrapping_add(s.peripheral_offset)
                    };
                    let memory = s.active_memory().wrapping_add(s.memory_offset);
                    let (source, destination) = if dir == 0 || dir == 2 {
                        (peripheral, memory)
                    } else {
                        (memory, peripheral)
                    };
                    if (dir != 1 || usize::from(s.level) < size) && port.source_busy(source) {
                        if dir == 1 {
                            port.dma_mut(controller).set_flag(stream, FEIF);
                            port.dma_irq_dirty(controller, stream);
                        }
                        break;
                    }
                    let failed = if s.fcr & FCR_DMDIS != 0 {
                        fifo_item(port, controller, stream, peripheral, size).is_err()
                    } else if dir == 1 && s.level != 0 {
                        let v = u32::from_le_bytes(s.fifo[..4].try_into().unwrap());
                        port.dma_mut(controller).streams[stream].level = 0;
                        port.write_beat(peripheral, size, v).is_err()
                    } else {
                        !port.memory_accessible(memory, size, dir != 1)
                            || port
                                .transfer(controller, stream, source, destination, size)
                                .is_err()
                    };
                    if failed && port.dma(controller).streams[stream].enabled() {
                        port.dma_mut(controller).streams[stream].cr &= !bit::CR_EN;
                        port.dma_mut(controller).set_flag(stream, bit::TEIF);
                    } else if port.dma(controller).streams[stream].enabled() {
                        // A timer-paced write can reset its own controller via RCC.
                        if dir != 2 && beat == 0 {
                            port.acknowledge(controller, stream);
                        }
                        let mut done = port.dma_mut(controller).streams[stream].finish_item();
                        if last.is_some() && beat + 1 == beats && !done.complete {
                            suspend(port, controller, stream);
                            port.dma_mut(controller).streams[stream].cr &= !CR_EN;
                            done.complete = true;
                        }
                        if dir == 1 && preload(port, controller, stream).is_err() {
                            port.dma_mut(controller).streams[stream].cr &= !CR_EN;
                            port.dma_mut(controller).set_flag(stream, TEIF);
                        }
                        if done.half {
                            port.dma_mut(controller).set_flag(stream, bit::HTIF);
                        }
                        if done.complete {
                            port.dma_mut(controller).set_flag(stream, bit::TCIF);
                            port.transfer_complete(controller, stream);
                            if port.dma(controller).streams[stream].enabled() {
                                let count = &mut reloads[controller * 8 + stream];
                                *count += 1;
                                if *count == 255 {
                                    port.diagnostic("DMA circular request did not deassert");
                                    port.clear_timer_requests();
                                    return;
                                }
                            }
                        }
                    }
                    port.dma_irq_dirty(controller, stream);
                    progressed = true;
                }
            }
        }
        if last.is_some() {
            return;
        }
        port.clear_timer_requests();
        if !progressed {
            break;
        }
    }
}

/// DMA register offsets (RM0383 §9.5).
pub mod reg {
    /// Low interrupt status register.
    pub const LISR: u32 = 0;
    /// High interrupt status register.
    pub const HISR: u32 = 4;
    /// Low interrupt flag clear register.
    pub const LIFCR: u32 = 8;
    /// High interrupt flag clear register.
    pub const HIFCR: u32 = 12;
    /// First stream register.
    pub const STREAM_BASE: u32 = 0x10;
    /// Byte distance between stream banks.
    pub const STREAM_STRIDE: u32 = 0x18;
    /// Last byte of the eighth stream register bank.
    pub const STREAM_LAST: u32 = STREAM_BASE + 8 * STREAM_STRIDE - 1;
}
/// DMA stream and status bits (RM0383 §9.5).
pub mod bit {
    /// Stream enable.
    pub const CR_EN: u32 = 1;
    /// Direct mode error interrupt enable.
    pub const CR_DMEIE: u32 = 1 << 1;
    /// Transfer error interrupt enable.
    pub const CR_TEIE: u32 = 1 << 2;
    /// Half transfer interrupt enable.
    pub const CR_HTIE: u32 = 1 << 3;
    /// Transfer complete interrupt enable.
    pub const CR_TCIE: u32 = 1 << 4;
    /// Peripheral flow controller.
    pub const CR_PFCTRL: u32 = 1 << 5;
    /// Circular mode.
    pub const CR_CIRC: u32 = 1 << 8;
    /// Peripheral increment.
    pub const CR_PINC: u32 = 1 << 9;
    /// Memory increment.
    pub const CR_MINC: u32 = 1 << 10;
    /// Peripheral increment offset size.
    pub const CR_PINCOS: u32 = 1 << 15;
    /// Double buffer mode.
    pub const CR_DBM: u32 = 1 << 18;
    /// Current target memory.
    pub const CR_CT: u32 = 1 << 19;
    /// Reserved bit excluded from the stream control write mask.
    pub const CR_RESERVED20: u32 = 1 << 20;
    /// Peripheral burst field.
    pub const CR_PBURST: u32 = 3 << 21;
    /// Memory burst field.
    pub const CR_MBURST: u32 = 3 << 23;
    /// FIFO error status.
    pub const FEIF: u32 = 1;
    /// Direct mode error status; zero-latency items cannot underrun.
    pub const DMEIF: u32 = 1 << 2;
    /// Transfer error status.
    pub const TEIF: u32 = 1 << 3;
    /// Half transfer status.
    pub const HTIF: u32 = 1 << 4;
    /// Transfer complete status.
    pub const TCIF: u32 = 1 << 5;
    /// FIFO threshold field.
    pub const FCR_FTH: u32 = 3;
    /// FIFO error interrupt enable.
    pub const FCR_FEIE: u32 = 1 << 7;
    /// Disable direct mode.
    pub const FCR_DMDIS: u32 = 1 << 2;
}
use bit::*;
use reg::*;

/// Writable stream control bits (RM0383 §9.5.4).
pub const CR_MASK: u32 = 0x0fef_ffff;
/// Writable FIFO control bits (RM0383 §9.5.8).
pub const FCR_MASK: u32 = FCR_FTH | FCR_DMDIS | FCR_FEIE;
const FLAG_MASK: u32 = FEIF | DMEIF | TEIF | HTIF | TCIF;
const SHIFT: [u32; 4] = [0, 6, 16, 22];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Architected stream registers and deterministic transfer cursor.
pub struct Stream {
    /// Stream control register.
    pub cr: u32,
    /// Remaining item count.
    pub ndtr: u32,
    /// Peripheral address.
    pub par: u32,
    /// Memory zero address.
    pub m0ar: u32,
    /// Memory one address.
    pub m1ar: u32,
    /// FIFO control register.
    pub fcr: u32,
    fifo: [u8; 16],
    level: u8,
    programmed: u32,
    peripheral_offset: u32,
    memory_offset: u32,
}
impl Default for Stream {
    fn default() -> Self {
        Self {
            cr: 0,
            ndtr: 0,
            par: 0,
            m0ar: 0,
            m1ar: 0,
            fcr: 0x21,
            fifo: [0; 16],
            level: 0,
            programmed: 0,
            peripheral_offset: 0,
            memory_offset: 0,
        }
    }
}
impl Stream {
    fn valid_saved_state(&self) -> bool {
        self.level <= 16
            && self.ndtr <= 0xffff
            && self.programmed <= 0xffff
            && self.peripheral_offset <= 0xffff * 4
            && self.memory_offset <= 0xffff * 4
            && (!self.enabled() || self.ndtr <= self.programmed)
    }
    /// Report the EN state exposed by SxCR (RM0383 §9.5.4).
    pub fn enabled(&self) -> bool {
        self.cr & CR_EN != 0
    }
    /// Decode the SxCR transfer direction (RM0383 §9.5.4).
    pub fn direction(&self) -> u32 {
        (self.cr >> 6) & 3
    }
    /// Decode the selected request channel (RM0383 §9.5.4).
    pub fn channel(&self) -> u32 {
        (self.cr >> 25) & 7
    }
    /// Decode PSIZE, excluding the reserved encoding (RM0383 §9.5.4).
    pub fn peripheral_size(&self) -> Option<usize> {
        size((self.cr >> 11) & 3)
    }
    /// Decode MSIZE, excluding the reserved encoding (RM0383 §9.5.4).
    pub fn memory_size(&self) -> Option<usize> {
        size((self.cr >> 13) & 3)
    }
    /// Select the current double-buffer target (RM0383 §9.3.9).
    pub fn active_memory(&self) -> u32 {
        if self.cr & CR_CT != 0 {
            self.m1ar
        } else {
            self.m0ar
        }
    }
    /// Byte span of a fixed-peripheral stream through the next circular reload.
    /// Reject inconsistent restored cursors before using it to bound DMA writes.
    pub fn circular_span(&self) -> Option<u32> {
        let size = self.peripheral_size()? as u32;
        let increment = self.cr & CR_MINC != 0;
        let offset = if increment {
            self.programmed.checked_sub(self.ndtr)? * size
        } else {
            0
        };
        (self.cr & (CR_CIRC | CR_DBM | CR_PINC) == CR_CIRC
            && self.fcr & FCR_DMDIS == 0
            && self.ndtr != 0
            && self.memory_offset == offset
            && self.peripheral_offset == 0)
            .then_some(if increment {
                self.programmed * size
            } else {
                size
            })
    }
    /// Capture the programmed count and reset address cursors (RM0383 §9.3.17).
    pub fn start(&mut self) {
        self.level = 0;
        if self.cr & CR_PFCTRL != 0 && self.direction() != 2 {
            self.ndtr = 0xffff;
        }
        self.programmed = self.ndtr;
        self.peripheral_offset = 0;
        self.memory_offset = 0;
    }
    /// Apply one item and flag HT when NDTR reaches floor(programmed/2), the ceiling item boundary (RM0383 §9.3.16).
    pub fn finish_item(&mut self) -> ItemDone {
        self.ndtr -= 1;
        if self.cr & CR_PINC != 0 {
            self.peripheral_offset += if self.cr & CR_PINCOS != 0 {
                4
            } else {
                self.peripheral_size().unwrap_or(1) as u32
            };
        }
        if self.fcr & FCR_DMDIS == 0 {
            self.advance_memory(self.peripheral_size().unwrap_or(1));
        }
        let half = self.programmed >= 2 && self.ndtr == self.programmed / 2;
        let complete = self.ndtr == 0;
        if complete {
            self.level = 0;
            if self.cr & CR_DBM != 0 {
                self.cr ^= CR_CT;
            }
            if self.cr & (CR_CIRC | CR_DBM) != 0 {
                self.ndtr = self.programmed;
                self.peripheral_offset = 0;
                self.memory_offset = 0;
            } else {
                self.cr &= !CR_EN;
            }
        }
        ItemDone { half, complete }
    }
}
/// Status transitions caused by one completed item.
pub struct ItemDone {
    /// The programmed transfer crossed its half-item boundary.
    pub half: bool,
    /// The programmed transfer reached zero remaining items.
    pub complete: bool,
}
fn size(field: u32) -> Option<usize> {
    match field {
        0 => Some(1),
        1 => Some(2),
        2 => Some(4),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// DMA controller register bank and eight streams.
pub struct Dma {
    /// Eight stream register banks.
    pub streams: [Stream; 8],
    /// Low and high interrupt status registers.
    pub flags: [u32; 2],
}
impl Default for Dma {
    fn default() -> Self {
        Self::new()
    }
}
impl Dma {
    /// SoC integration: validate all restored stream cursors before servicing this controller.
    pub fn valid_saved_state(&self) -> bool {
        self.streams.iter().all(Stream::valid_saved_state)
    }
    /// Construct reset register values (RM0383 §9.5).
    pub fn new() -> Self {
        Self {
            streams: std::array::from_fn(|_| Stream::default()),
            flags: [0; 2],
        }
    }
    /// Read architected registers without side effects (RM0383 §9.5).
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            LISR => self.flags[0],
            HISR => self.flags[1],
            LIFCR | HIFCR => 0,
            STREAM_BASE..=STREAM_LAST => {
                let index = ((offset - STREAM_BASE) / STREAM_STRIDE) as usize;
                let s = &self.streams[index];
                match (offset - STREAM_BASE) % STREAM_STRIDE {
                    0 => s.cr,
                    4 => s.ndtr,
                    8 => s.par,
                    12 => s.m0ar,
                    16 => s.m1ar,
                    20 => {
                        (s.fcr & !0x38)
                            | (match if s.fcr & FCR_DMDIS == 0 { 0 } else { s.level } {
                                0 => 4,
                                16 => 5,
                                n => u32::from(n / 4),
                            } << 3)
                    }
                    _ => 0,
                }
            }
            _ => 0,
        }
    }
    /// Identify software-writable bits for bus lane merging (RM0383 §9.5).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            LIFCR | HIFCR => SHIFT.iter().fold(0, |m, b| m | (FLAG_MASK << b)),
            STREAM_BASE..=STREAM_LAST => match (offset - STREAM_BASE) % STREAM_STRIDE {
                0 => CR_MASK,
                4 => 0xffff,
                8 | 12 | 16 => u32::MAX,
                20 => FCR_MASK,
                _ => 0,
            },
            _ => 0,
        }
    }
    /// Apply a register write and report a new stream start (RM0383 §9.3.17).
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> Option<usize> {
        if offset == LIFCR || offset == HIFCR {
            let bank = ((offset - LIFCR) / 4) as usize;
            self.flags[bank] &= !(value & lanes & Self::writable_mask(offset));
            return None;
        }
        if !(STREAM_BASE..=STREAM_LAST).contains(&offset) {
            return None;
        }
        let index = ((offset - STREAM_BASE) / STREAM_STRIDE) as usize;
        let slot = (offset - STREAM_BASE) % STREAM_STRIDE;
        let enabled = self.streams[index].enabled();
        let s = &mut self.streams[index];
        match slot {
            0 => {
                // RM0383 §9.3.17: configuration is latched while EN is high; interrupt enables remain writable.
                let mask = if enabled {
                    CR_EN | CR_DMEIE | CR_TEIE | CR_HTIE | CR_TCIE
                } else {
                    CR_MASK & !CR_RESERVED20
                };
                s.cr = merge(s.cr, value, lanes, mask);
                let starting = !enabled && s.enabled();
                if enabled && !s.enabled() {
                    // With zero-latency items, suspension completes at this boundary.
                    self.flags[index / 4] |= TCIF << SHIFT[index % 4];
                }
                if starting {
                    s.start();
                }
                if starting { Some(index) } else { None }
            }
            4 if !enabled => {
                s.ndtr = merge(s.ndtr, value, lanes, 0xffff);
                None
            }
            8 if !enabled => {
                s.par = merge(s.par, value, lanes, u32::MAX);
                None
            }
            12 if !enabled || s.cr & (CR_DBM | CR_CT) == (CR_DBM | CR_CT) => {
                s.m0ar = merge(s.m0ar, value, lanes, u32::MAX);
                None
            }
            16 if !enabled || s.cr & (CR_DBM | CR_CT) == CR_DBM => {
                s.m1ar = merge(s.m1ar, value, lanes, u32::MAX);
                None
            }
            12 | 16 if enabled && s.cr & CR_DBM != 0 => {
                // RM0383 §9.3.9: writing the active target is a transfer error.
                s.cr &= !CR_EN;
                self.flags[index / 4] |= TEIF << SHIFT[index % 4];
                None
            }
            20 => {
                s.fcr = merge(
                    s.fcr,
                    value,
                    lanes,
                    if enabled { FCR_FEIE } else { FCR_MASK },
                );
                None
            }
            _ => None,
        }
    }
    /// Latch an architected stream status flag (RM0383 §9.5.1).
    pub fn set_flag(&mut self, stream: usize, flag: u32) {
        self.flags[stream / 4] |= flag << SHIFT[stream % 4];
    }
    /// Isolate one stream's status bits (RM0383 §9.5.1).
    pub fn stream_flags(&self, stream: usize) -> u32 {
        (self.flags[stream / 4] >> SHIFT[stream % 4]) & FLAG_MASK
    }
    /// Assert only enabled status causes (RM0383 §9.5.1).
    pub fn irq(&self, stream: usize) -> bool {
        let flags = self.stream_flags(stream);
        let s = &self.streams[stream];
        flags & (DMEIF | TEIF | HTIF | TCIF) & (s.cr << 1) != 0
            || flags & FEIF != 0 && s.fcr & (FCR_FEIE) != 0
    }
}

impl mimop::state::RestoreState for Dma {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("Dma state".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}
