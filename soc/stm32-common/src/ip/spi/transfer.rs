use mimop::{
    board_io::{InputError, SpiResult, SpiTransfer},
    time::Tick,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct External {
    request: SpiTransfer,
    result: SpiResult,
    start: Tick,
    clock: u64,
    cycles: u64,
    bits: u8,
    pub(crate) drain: bool,
}

impl External {
    /// Map STM32 peripheral numbers to slots only after checking the instance count.
    pub fn submit<T>(
        controllers: &mut [T],
        wire: Option<&crate::ip::spi_cs::Wire>,
        request: SpiTransfer,
        now: Tick,
        hz: u64,
        port: impl FnOnce(&mut T) -> (u8, &mut Option<Box<Self>>),
    ) -> Result<usize, InputError> {
        let i = usize::from(request.bus).wrapping_sub(1);
        let controller = controllers
            .get_mut(i)
            .ok_or_else(|| InputError::InvalidArgument("SPI bus".into()))?;
        let (bits, slot) = port(controller);
        if slot.is_some() || wire.is_some_and(|w| w.contains(request.bus)) {
            return Err(InputError::Unsupported("SPI bus occupied".into()));
        }
        *slot = Some(Self::new(request, now, hz, bits)?);
        Ok(i)
    }

    pub fn new(
        request: SpiTransfer,
        now: Tick,
        hz: u64,
        bits: u8,
    ) -> Result<Box<Self>, InputError> {
        request.validate()?;
        if !(4..=32).contains(&bits) || bits > 16 && !request.words.len().is_multiple_of(2) {
            return Err(InputError::Unsupported(
                "SPI frame width or incomplete wide frame".into(),
            ));
        }
        Ok(Box::new(Self {
            result: SpiResult {
                bus: request.bus,
                words: vec![],
            },
            request,
            start: now,
            clock: hz,
            cycles: 0,
            bits,
            drain: false,
        }))
    }
    pub fn due(&self) -> Option<Tick> {
        if self.result.words.len() >= self.request.words.len() {
            return None;
        }
        let cycles = self.cycles.saturating_add(self.bits.into());
        let ticks = cycles
            .saturating_mul(self.clock)
            .div_ceil(self.request.hz.max(1).into());
        Some(Tick(self.start.0.saturating_add(ticks)))
    }
    pub(crate) fn valid(&self) -> bool {
        self.request.validate().is_ok()
            && self.request.bus == self.result.bus
            && self.clock != 0
            && (4..=32).contains(&self.bits)
            && self.result.words.len() <= self.request.words.len()
    }
    pub(crate) fn advance(
        &mut self,
        now: Tick,
        mut shift: impl FnMut(u32, u8, bool) -> (Option<u32>, u8),
    ) {
        while self.due().is_some_and(|t| t <= now) {
            let rest = &self.request.words[self.result.words.len()..];
            let wide = self.bits > 16;
            let word = if wide {
                let Some(&lo) = rest.get(1) else {
                    self.result.words.push(None);
                    break;
                };
                (u32::from(rest[0]) << 16) | u32::from(lo)
            } else {
                rest[0].into()
            };
            let (reply, bits) = shift(word, self.bits, std::mem::take(&mut self.drain));
            if wide {
                self.result.words.push(reply.map(|v| (v >> 16) as u16));
            }
            self.result.words.push(reply.map(|v| v as u16));
            self.cycles = self.cycles.saturating_add(self.bits.into());
            self.bits = bits;
        }
    }
    pub fn take(slot: &mut Option<Box<Self>>) -> Option<SpiResult> {
        if slot.as_ref()?.due().is_some() {
            return None;
        }
        Some(slot.take()?.result)
    }
}

pub(crate) fn crc(mut state: u32, poly: u32, width: u8, data: u32, bits: u8, lsb: bool) -> u32 {
    let wire = super::engine::wire_order(data, bits, lsb);
    for i in (0..bits).rev() {
        let feedback = (state >> (width - 1)) ^ (wire >> i);
        state <<= 1;
        if feedback & 1 != 0 {
            state ^= poly;
        }
    }
    state & (u32::MAX >> (32 - width))
}
