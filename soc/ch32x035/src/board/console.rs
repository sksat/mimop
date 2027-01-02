use super::*;
use crate::Drive;
use mimop::board_io::{UartLineConfig, UartParity};
use std::collections::VecDeque;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Console {
    pub rx: VecDeque<(u64, Option<bool>)>,
    pub output: Vec<u8>,
    frame: Option<Frame>,
    high: bool,
    pub(super) baud: Option<std::num::NonZeroU32>,
}

#[derive(Serialize, Deserialize)]
struct Frame {
    next: u64,
    period: u64,
    bit: u8,
    byte: u16,
    format: crate::Format,
}

impl Console {
    pub fn valid(&self, now: u64) -> bool {
        self.rx.iter().is_sorted_by_key(|e| e.0)
            && self.rx.front().is_none_or(|e| e.0 >= now)
            && self.frame.as_ref().is_none_or(|f| {
                f.format.valid() && f.bit <= f.format.stop() && f.next > now && f.period > 0
            })
    }

    // Sample D6 at bit centres, including across run and snapshot boundaries.
    fn sample(&mut self, now: u64) -> Result<(), String> {
        while let Some(f) = &mut self.frame {
            if f.next > now {
                break;
            }
            match f.bit {
                0 if self.high => {
                    self.frame = None;
                    break;
                }
                i if i < f.format.stop() && self.high => f.byte |= 1 << (f.bit - 1),
                i if i == f.format.stop() => {
                    if self.high && f.format.encode(f.byte) == f.byte {
                        self.output.push(
                            u8::try_from(f.byte & ((1 << f.format.data) - 1))
                                .map_err(|_| "console cannot represent nine-bit USART data")?,
                        )
                    }
                    self.frame = None;
                    break;
                }
                _ => {}
            }
            f.bit += 1;
            f.next =
                f.next
                    .saturating_add(if f.bit == f.format.stop() && f.format.stop_halves == 1 {
                        f.period - f.period / 4
                    } else {
                        f.period
                    });
        }
        Ok(())
    }
}

impl<W: Wiring> Board<W> {
    pub(super) fn line(&self, i: u8, tx: bool) -> Option<UartLineConfig> {
        if i != 0 {
            return None;
        }
        let mut period = self.soc.uart_bit_ticks(B, if tx { 10 } else { 11 }, tx)?;
        if !tx && let Some(baud) = self.io.console.baud {
            let rate = u64::from(baud.get());
            period = ((self.sys_clk_hz() + rate / 2) / rate).max(1);
        }
        let fmt = self.soc.bus.console_format();
        Some(UartLineConfig {
            bit_ticks_num: period,
            bit_ticks_den: 1,
            data_bits: fmt.data,
            parity: match fmt.odd {
                None => UartParity::None,
                Some(true) => UartParity::Odd,
                Some(false) => UartParity::Even,
            },
            stop_bits: fmt.stop_halves.div_ceil(2),
        })
    }

    pub(super) fn observe_tx(&mut self) -> Result<(), String> {
        let c = &mut self.io.console;
        for e in self.soc.take_pad_edges() {
            let pin = e.port as u8 * 16 + e.pin as u8;
            self.io.strips.edge(e.tick, pin, e.state.high);
            if (e.port, e.pin) != (B, 10) {
                continue;
            }
            c.sample(e.tick)?;
            if let Some(period) = e.uart_bit_ticks {
                if c.high && !e.state.high && c.frame.is_none() {
                    c.frame = Some(Frame {
                        next: e.tick + period / 2,
                        period,
                        bit: 0,
                        byte: 0,
                        format: e.format,
                    })
                }
            } else {
                c.frame = None
            }
            c.high = e.state.high;
        }
        c.sample(self.soc.now)
    }

    pub(super) fn receive(&mut self) -> Result<(), String> {
        while self
            .io
            .console
            .rx
            .front()
            .is_some_and(|e| e.0 <= self.soc.now)
        {
            match self.io.console.rx.pop_front().unwrap().1 {
                Some(high) => {
                    self.soc
                        .drive_pad(B, 11, if high { Drive::High } else { Drive::Low })?
                }
                None => self.apply(27)?,
            }
        }
        Ok(())
    }
}
