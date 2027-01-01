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
    /// The endpoint supports FIFO packing of contiguous memory items.
    fn supports_packing(&self, _controller: usize, _stream: usize) -> bool {
        false
    }
    /// The endpoint can reserve a complete burst before its first item.
    fn supports_burst(&self, _controller: usize, _stream: usize) -> bool {
        false
    }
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
    fn dma_irq_dirty(&mut self);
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
    } else if s.fcr & bit::FCR_DMDIS == 0 {
        // RM0383 §9.5.5: direct mode derives memory size and disables bursts.
        s.cr = (s.cr & !(3 << 13 | bit::CR_PBURST | bit::CR_MBURST)) | (((s.cr >> 11) & 3) << 13);
    }
    let dma = port.dma(controller);
    let s = &dma.streams[stream];
    let cr = s.cr;
    let reason = if s.direction() == 3 {
        Some("unsupported: DMA reserved direction")
    } else if cr & bit::CR_PFCTRL != 0 {
        Some("unsupported: DMA PFCTRL")
    } else if (cr & bit::CR_PBURST != 0
        // A memory burst only groups FIFO refills, which zero-latency items
        // cannot observe; embassy's waveform_up pairs Incr8 with timer requests.
        || (cr & bit::CR_MBURST != 0 && port.timer_request(controller, stream).is_none()))
        && !port.supports_burst(controller, stream)
    {
        Some("unsupported: DMA burst")
    } else if cr & bit::CR_PINCOS != 0 {
        Some("unsupported: DMA PINCOS")
    } else if s.memory_size().is_none()
        || s.peripheral_size().is_none()
        || (s.memory_size() != s.peripheral_size() && !port.supports_packing(controller, stream))
    {
        Some("unsupported: DMA FIFO packing")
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
    if s.direction() != 2 {
        if port.timer_request(controller, stream).is_some() {
            return DmaStart::Valid;
        }
        let Some(register) = port.request_register(controller, stream, s.channel(), s.direction())
        else {
            return DmaStart::Unsupported(format!(
                "unsupported: DMA{} stream {} channel {} request",
                controller + 1,
                stream,
                s.channel()
            ));
        };
        // USART requests clear only on DR access; another PAR leaves a level request
        // asserted and a zero-latency circular stream would never return.
        if s.par != register || cr & bit::CR_PINC != 0 {
            return DmaStart::Unsupported(
                "unsupported: DMA peripheral address is not the request's data register".into(),
            );
        }
    }
    DmaStart::Valid
}

/// SoC integration: service active requests until no stream progresses; the caller prevents reentry.
pub fn service(port: &mut impl DmaPort) {
    // Timer pulses expire after the first pass. One pass can expose a new TXE request when DR starts shifting.
    loop {
        let mut progressed = false;
        for controller in 0..2 {
            if !port.controller_clocked(controller) {
                continue;
            }
            for stream in 0..8 {
                let s = &port.dma(controller).streams[stream];
                if !s.enabled() || s.ndtr == 0 {
                    continue;
                }
                let dir = s.direction();
                let requested = if dir == 2 {
                    true
                } else {
                    port.timer_request(controller, stream)
                        .or_else(|| port.request(controller, stream, s.channel(), dir))
                        .unwrap_or(false)
                };
                if !requested {
                    continue;
                }
                let par = s.par.wrapping_add(s.peripheral_offset);
                let burst = if dir != 2 && par & 0xff == 0x4c {
                    port.timer_burst(par)
                } else {
                    None
                };
                let (base, beats, stride) = match burst {
                    Some((base, beats)) => (base, beats, 4),
                    None if dir == 1 => (par, port.fixed_write_beats(par), 0),
                    None => (par, 1, 0),
                };
                for beat in 0..beats {
                    let s = &port.dma(controller).streams[stream];
                    if !s.enabled() || s.ndtr == 0 {
                        break;
                    }
                    let size = s.peripheral_size().unwrap_or(1);
                    let peripheral = base.wrapping_add(stride * beat);
                    let memory = s.active_memory().wrapping_add(s.memory_offset);
                    let (source, destination) = if dir == 0 || dir == 2 {
                        (peripheral, memory)
                    } else {
                        (memory, peripheral)
                    };
                    if port.source_busy(source) {
                        break;
                    }
                    if !port.memory_accessible(memory, size, dir != 1)
                        || (dir == 2 && !port.memory_accessible(peripheral, size, false))
                        || port
                            .transfer(controller, stream, source, destination, size)
                            .is_err()
                    {
                        port.dma_mut(controller).streams[stream].cr &= !bit::CR_EN;
                        port.dma_mut(controller).set_flag(stream, bit::TEIF);
                    } else if port.dma(controller).streams[stream].enabled() {
                        // A timer-paced write can reset its own controller via RCC.
                        let done = port.dma_mut(controller).streams[stream].finish_item();
                        if done.half {
                            port.dma_mut(controller).set_flag(stream, bit::HTIF);
                        }
                        if done.complete {
                            port.dma_mut(controller).set_flag(stream, bit::TCIF);
                            port.transfer_complete(controller, stream);
                        }
                    }
                    port.dma_irq_dirty();
                    progressed = true;
                }
            }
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
    /// FIFO error status; zero-latency items cannot overrun the unmodelled FIFO.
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
            programmed: 0,
            peripheral_offset: 0,
            memory_offset: 0,
        }
    }
}
impl Stream {
    fn valid_saved_state(&self) -> bool {
        self.ndtr <= 0xffff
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
        self.programmed = self.ndtr;
        self.peripheral_offset = 0;
        self.memory_offset = 0;
    }
    /// Apply one item and flag HT when NDTR reaches floor(programmed/2), the ceiling item boundary (RM0383 §9.3.16).
    pub fn finish_item(&mut self) -> ItemDone {
        self.ndtr -= 1;
        if self.cr & CR_PINC != 0 {
            self.peripheral_offset += self.peripheral_size().unwrap_or(1) as u32;
        }
        if self.cr & CR_MINC != 0 {
            // NDTR counts peripheral items even when the FIFO packs memory bytes.
            self.memory_offset += self.peripheral_size().unwrap_or(1) as u32;
        }
        let half = self.programmed >= 2 && self.ndtr == self.programmed / 2;
        let complete = self.ndtr == 0;
        if complete {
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
                    20 => s.fcr,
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
    /// Assert only enabled status causes; FEIF/DMEIF stay clear with zero-latency items (RM0383 §9.5.1).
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
