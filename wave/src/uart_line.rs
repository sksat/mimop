use essiun_core::board_io::{UartLineConfig, UartParity};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedByte {
    pub start_tick: u64,
    pub end_tick: u64,
    pub byte: u8,
    pub framing_error: bool,
    pub parity_error: bool,
}
fn bits(cfg: UartLineConfig) -> u64 {
    1 + u64::from(cfg.data_bits)
        + u64::from(cfg.parity != UartParity::None)
        + u64::from(cfg.stop_bits)
}
pub fn frame_ticks(cfg: UartLineConfig) -> Result<u64, String> {
    if cfg.bit_ticks_den == 0
        || cfg.bit_ticks_num == 0
        || !(5..=8).contains(&cfg.data_bits)
        || !(1..=2).contains(&cfg.stop_bits)
    {
        return Err("invalid UART line configuration".into());
    }
    let n = u128::from(bits(cfg)) * u128::from(cfg.bit_ticks_num);
    u64::try_from(n / u128::from(cfg.bit_ticks_den)).map_err(|_| "UART frame overflow".into())
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UartFrame {
    pub start_tick: u64,
    pub byte: u8,
    pub cfg: UartLineConfig,
}
impl UartFrame {
    pub fn new(start_tick: u64, byte: u8, cfg: UartLineConfig) -> Result<Self, String> {
        frame_ticks(cfg)?;
        Ok(Self {
            start_tick,
            byte,
            cfg,
        })
    }
    pub fn boundary(&self, bit: u64) -> Result<u64, String> {
        let offset = u128::from(bit) * u128::from(self.cfg.bit_ticks_num)
            / u128::from(self.cfg.bit_ticks_den);
        self.start_tick
            .checked_add(u64::try_from(offset).map_err(|_| "UART tick overflow")?)
            .ok_or("UART tick overflow".into())
    }
    pub fn end_tick(&self) -> Result<u64, String> {
        self.boundary(bits(self.cfg))
    }
    pub fn levels(&self) -> Vec<bool> {
        let cfg = self.cfg;
        let mut levels = vec![false];
        for i in 0..cfg.data_bits {
            levels.push(self.byte & (1 << i) != 0)
        }
        if cfg.parity != UartParity::None {
            let odd = (self.byte & ((1u16 << cfg.data_bits) - 1) as u8).count_ones() % 2 == 1;
            levels.push(if cfg.parity == UartParity::Even {
                odd
            } else {
                !odd
            })
        }
        levels.extend(std::iter::repeat_n(true, usize::from(cfg.stop_bits)));
        levels
    }
}
#[derive(Debug, Default, Clone)]
pub struct UartLineSynth {
    pub line_free_at: u64,
    last_level: Option<bool>,
}
impl UartLineSynth {
    pub fn push(
        &mut self,
        tick: u64,
        byte: u8,
        cfg: UartLineConfig,
    ) -> Result<Vec<(u64, bool)>, String> {
        let start = tick.max(self.line_free_at);
        let frame = UartFrame::new(start, byte, cfg)?;
        let mut edges = Vec::new();
        let mut last = self.last_level.unwrap_or(true);
        for (k, level) in frame.levels().into_iter().enumerate() {
            let at = frame.boundary(k as u64)?;
            if level != last {
                edges.push((at, level));
                last = level
            }
        }
        self.last_level = Some(true);
        self.line_free_at = frame.end_tick()?;
        Ok(edges)
    }
}
pub struct UartLineDecoder;
impl UartLineDecoder {
    pub fn decode(
        edges: &[(u64, bool)],
        idle_level_at_start: bool,
        cfg: UartLineConfig,
    ) -> Vec<DecodedByte> {
        if frame_ticks(cfg).is_err() {
            return Vec::new();
        }
        let level_at = |t: u64| {
            let count = edges.partition_point(|&(at, _)| at <= t);
            edges
                .get(count.wrapping_sub(1))
                .filter(|_| count > 0)
                .map_or(idle_level_at_start, |&(_, level)| level)
        };
        let mut out = Vec::new();
        let mut next = 0;
        let mut prev = idle_level_at_start;
        for &(start, level) in edges {
            if start < next {
                prev = level;
                continue;
            }
            if prev && !level {
                let mid = |bit: u64| {
                    start.saturating_add(
                        ((u128::from(bit) * 2 + 1) * u128::from(cfg.bit_ticks_num)
                            / (2 * u128::from(cfg.bit_ticks_den))) as u64,
                    )
                };
                if !level_at(mid(0)) {
                    let mut byte = 0u8;
                    for bit in 0..cfg.data_bits {
                        if level_at(mid(1 + u64::from(bit))) {
                            byte |= 1 << bit
                        }
                    }
                    let parity_bit = 1 + u64::from(cfg.data_bits);
                    let parity_error = if cfg.parity == UartParity::None {
                        false
                    } else {
                        let odd = byte.count_ones() % 2 == 1;
                        level_at(mid(parity_bit))
                            != if cfg.parity == UartParity::Even {
                                odd
                            } else {
                                !odd
                            }
                    };
                    let stop = parity_bit + u64::from(cfg.parity != UartParity::None);
                    let framing_error =
                        (0..cfg.stop_bits).any(|i| !level_at(mid(stop + u64::from(i))));
                    let end = start.saturating_add(frame_ticks(cfg).unwrap());
                    out.push(DecodedByte {
                        start_tick: start,
                        end_tick: end,
                        byte,
                        framing_error,
                        parity_error,
                    });
                    next = end;
                }
            }
            prev = level;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::board_io::{UartLineConfig, UartParity};
    use proptest::prelude::*;
    proptest! { #[test] fn round_trip(
        bytes in proptest::collection::vec(any::<u8>(), 1..10),
        numerator in 16u64..100, denominator in 1u64..5,
        gap in 0u64..100, data_bits in 5u8..9,
        parity in 0u8..3, stop_bits in 1u8..3,
    ) {
        let parity = match parity { 0 => UartParity::None, 1 => UartParity::Even, _ => UartParity::Odd };
        let cfg = UartLineConfig { bit_ticks_num: numerator, bit_ticks_den: denominator, data_bits, parity, stop_bits };
        let mut synth = UartLineSynth::default();
        let mut edges = Vec::new();
        let mut at = gap;
        for b in &bytes { edges.extend(synth.push(at, *b, cfg).unwrap()); at = synth.line_free_at + gap; }
        let decoded = UartLineDecoder::decode(&edges, true, cfg);
        let mask = ((1u16 << data_bits) - 1) as u8;
        prop_assert_eq!(decoded.iter().map(|d| d.byte).collect::<Vec<_>>(), bytes.iter().map(|b| b & mask).collect::<Vec<_>>());
        prop_assert!(decoded.iter().all(|d| !d.framing_error && !d.parity_error));
    }}
}
#[cfg(test)]
mod frame_tests {
    use super::*;
    #[test]
    fn frame_places_bits_at_rational_boundaries() {
        let cfg = UartLineConfig {
            bit_ticks_num: 25,
            bit_ticks_den: 2,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let frame = UartFrame::new(10, 0x01, cfg).unwrap();
        assert_eq!(frame.boundary(0).unwrap(), 10);
        assert_eq!(frame.boundary(1).unwrap(), 22);
        assert_eq!(frame.boundary(2).unwrap(), 35);
        assert_eq!(frame.end_tick().unwrap(), 135);
    }
}
#[cfg(test)]
mod scaling_tests {
    use super::*;
    #[test]
    fn decodes_large_uart_capture() {
        let cfg = UartLineConfig {
            bit_ticks_num: 10,
            bit_ticks_den: 1,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let mut synth = UartLineSynth::default();
        let mut edges = Vec::new();
        for _ in 0..50_000 {
            edges.extend(synth.push(0, 0x55, cfg).unwrap());
        }
        let decoded = UartLineDecoder::decode(&edges, true, cfg);
        assert_eq!(decoded.len(), 50_000);
        assert!(decoded.iter().all(|d| d.byte == 0x55 && !d.framing_error));
    }
}
