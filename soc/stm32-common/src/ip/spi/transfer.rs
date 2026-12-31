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
    period: u64,
}

impl External {
    pub fn new(
        request: SpiTransfer,
        now: Tick,
        hz: u64,
        bits: u8,
    ) -> Result<Box<Self>, InputError> {
        request.validate()?;
        if bits > 16 {
            return Err(InputError::Unsupported(
                "SPI host frames above 16 bits".into(),
            ));
        }
        Ok(Box::new(Self {
            result: SpiResult {
                bus: request.bus,
                words: vec![],
            },
            request,
            start: now,
            period: hz.saturating_mul(bits.into()),
        }))
    }
    pub fn due(&self) -> Option<Tick> {
        let n = self.result.words.len();
        (n < self.request.words.len()).then(|| {
            Tick(
                self.start.0.saturating_add(
                    self.period
                        .saturating_mul(n as u64 + 1)
                        .div_ceil(u64::from(self.request.hz.max(1))),
                ),
            )
        })
    }
    pub fn advance(&mut self, now: Tick, bits: u8, mut shift: impl FnMut(u32, u8) -> Option<u32>) {
        while self.due().is_some_and(|t| t <= now) {
            let word = self.request.words[self.result.words.len()];
            self.result
                .words
                .push(shift(word.into(), bits).map(|v| v as u16));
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
