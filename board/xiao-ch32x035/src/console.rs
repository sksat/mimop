use super::*;
use mimop_ch32x035::Drive;
use mimop_core::board_io::{UartLineConfig, UartParity};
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
    byte: u8,
}

impl Console {
    pub fn valid(&self, now: u64) -> bool {
        self.rx.iter().is_sorted_by_key(|e| e.0)
            && self.rx.front().is_none_or(|e| e.0 >= now)
            && self
                .frame
                .as_ref()
                .is_none_or(|f| f.bit <= 9 && f.next > now && f.period > 0)
    }

    // Sample D6 at bit centres, including across run and snapshot boundaries.
    fn sample(&mut self, now: u64) {
        while let Some(f) = &mut self.frame {
            if f.next > now {
                break;
            }
            match f.bit {
                0 if self.high => {
                    self.frame = None;
                    break;
                }
                1..=8 if self.high => f.byte |= 1 << (f.bit - 1),
                9 => {
                    if self.high {
                        self.output.push(f.byte)
                    }
                    self.frame = None;
                    break;
                }
                _ => {}
            }
            f.bit += 1;
            f.next = f.next.saturating_add(f.period);
        }
    }
}

impl XiaoCh32x035System {
    pub(super) fn line(&self, i: u8, tx: bool) -> Option<UartLineConfig> {
        if i != 0 {
            return None;
        }
        let mut period = self.soc.uart_bit_ticks(B, if tx { 10 } else { 11 }, tx)?;
        if !tx && let Some(baud) = self.io.console.baud {
            let rate = u64::from(baud.get());
            period = ((self.sys_clk_hz() + rate / 2) / rate).max(1);
        }
        Some(UartLineConfig {
            bit_ticks_num: period,
            bit_ticks_den: 1,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        })
    }

    pub(super) fn observe_tx(&mut self) {
        let c = &mut self.io.console;
        for e in self.soc.take_pad_edges() {
            if (e.port, e.pin) != (B, 10) {
                continue;
            }
            c.sample(e.tick);
            if let Some(period) = e.uart_bit_ticks {
                if c.high && !e.state.high && c.frame.is_none() {
                    c.frame = Some(Frame {
                        next: e.tick + period / 2,
                        period,
                        bit: 0,
                        byte: 0,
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
