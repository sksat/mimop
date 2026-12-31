use super::*;
use mimop::board_io::{I2cResult, I2cTransfer, InputError, SpiResult, SpiTransfer};
use std::collections::VecDeque;

#[derive(Default, Serialize, Deserialize)]
pub struct Host {
    slots: [Option<Transaction>; 3],
    pub spi: VecDeque<SpiResult>,
    pub i2c: VecDeque<I2cResult>,
}
#[derive(Serialize, Deserialize)]
enum Transaction {
    Spi(SpiTransfer, SpiResult),
    I2c {
        request: I2cTransfer,
        result: I2cResult,
        addressing: bool,
        read: bool,
        written: usize,
    },
}
impl Transaction {
    fn period(&self) -> u64 {
        let (bits, hz, completed) = match self {
            Self::Spi(x, r) => (8, x.hz, r.words.len()),
            Self::I2c {
                request, result, ..
            } => (9, request.hz, result.acks.len() + result.bytes.len()),
        };
        // Round cumulative host clocks so stretching only adds the time spent waiting.
        let hz = u64::from(hz);
        let clocks = 64_000_000u64 * bits;
        let phase = (completed as u64 % hz) * clocks % hz;
        (phase + clocks).div_ceil(hz) - u64::from(phase != 0)
    }
}
impl Bus {
    pub fn spi_transfer(&mut self, x: SpiTransfer) -> Result<(), InputError> {
        x.validate()?;
        let bus = x.bus;
        let i = bus as usize;
        if i > 2 {
            return Err(InputError::InvalidArgument("SPIS0, 1 or 2".into()));
        }
        if x.hz > 512_000_000 {
            return Err(InputError::Unsupported(
                "SPI word shorter than one tick".into(),
            ));
        }
        if x.words.iter().any(|w| *w > 255) {
            return Err(InputError::InvalidArgument("SPIS requires bytes".into()));
        }
        if self.master[i].mode != 2 || self.host.slots[i].is_some() || self.master[i].selected() {
            return Err(InputError::Unsupported("SPIS disabled or busy".into()));
        }
        self.with_master(i, None, |m, c| m.select(true, c))
            .ok_or_else(|| InputError::InvalidArgument("SPIS EasyDMA range".into()))?;
        self.queue(
            i,
            Transaction::Spi(
                x,
                SpiResult {
                    bus,
                    ..Default::default()
                },
            ),
        );
        Ok(())
    }
    pub fn i2c_transfer(&mut self, x: I2cTransfer) -> Result<(), InputError> {
        x.validate()?;
        let bus = x.bus;
        let i = bus as usize;
        if x.hz > 576_000_000 {
            return Err(InputError::Unsupported(
                "I2C byte shorter than one tick".into(),
            ));
        }
        if i >= 2 || self.host.slots[i].is_some() || self.master[i].selected() {
            return Err(InputError::Unsupported("TWIS bus unavailable".into()));
        }
        let read = x.write.is_empty() && x.read != 0;
        self.queue(
            i,
            Transaction::I2c {
                request: x,
                result: I2cResult {
                    bus,
                    ..Default::default()
                },
                addressing: true,
                read,
                written: 0,
            },
        );
        Ok(())
    }
    fn queue(&mut self, i: usize, t: Transaction) {
        self.serial_due[6 + i] = (!self.master[i].stretching()).then(|| self.now + t.period());
        self.host.slots[i] = Some(t);
        self.schedule_serial()
    }
    pub(super) fn wake_target(&mut self, i: usize) {
        if let Some(t) = self.host.slots[i].as_ref() {
            if self.master[i].stretching() {
                self.serial_due[6 + i] = None
            } else {
                self.serial_due[6 + i].get_or_insert(self.now + t.period());
            }
            self.schedule_serial()
        }
    }
    pub(super) fn host_advance(&mut self, i: usize) {
        self.serial_due[6 + i] = None;
        self.schedule_serial();
        let Some(mut t) = self.host.slots[i].take() else {
            return;
        };
        let done = self.with_master(i, None, |m, c| {
            Some(match &mut t {
                Transaction::Spi(x, r) => {
                    r.words.push(
                        (m.mode == 2).then(|| m.exchange(c, x.words[r.words.len()] as u8).into()),
                    );
                    let done = r.words.len() == x.words.len();
                    if done {
                        m.select(false, c)?
                    }
                    done
                }
                Transaction::I2c {
                    request: x,
                    result: r,
                    addressing,
                    read,
                    written,
                } => {
                    let ack = if *addressing {
                        *addressing = false;
                        let ack = m.mode == 9 && m.command(c, x.address, *read);
                        r.acks.push(ack);
                        ack
                    } else if m.mode != 9 || !m.selected() {
                        false
                    } else if *read {
                        r.bytes.push(m.transmit(c));
                        true
                    } else {
                        let ack = m.receive(c, x.write[*written]);
                        *written += 1;
                        r.acks.push(ack);
                        ack
                    };
                    let done = !ack
                        || if *read {
                            r.bytes.len() == x.read as usize
                        } else {
                            *written == x.write.len()
                        };
                    if done && ack && !*read && x.read > 0 {
                        if !x.restart {
                            m.end_command(c)
                        }
                        *read = true;
                        *addressing = true;
                        false
                    } else {
                        if done {
                            m.end_command(c)
                        }
                        done
                    }
                }
            })
        });
        match (done, t) {
            (Some(false), t) => self.queue(i, t),
            (_, Transaction::Spi(_, r)) => self.host.spi.push_back(r),
            (_, Transaction::I2c { result, .. }) => self.host.i2c.push_back(result),
        }
    }
}
impl Bus {
    pub(super) fn valid_host(&self) -> bool {
        self.host.slots.iter().enumerate().all(|(i, t)| {
            let due = self.serial_due[6 + i];
            let Some(t) = t else { return due.is_none() };
            due.is_some() != self.master[i].stretching()
                && match t {
                    Transaction::Spi(x, r) => {
                        x.validate().is_ok()
                            && x.hz <= 512_000_000
                            && x.words.iter().all(|w| *w <= 255)
                            && x.bus as usize == i
                            && x.bus == r.bus
                            && r.words.len() < x.words.len()
                    }
                    Transaction::I2c {
                        request: x,
                        result: r,
                        read,
                        written,
                        addressing,
                    } => {
                        i < 2
                            && x.validate().is_ok()
                            && x.hz <= 576_000_000
                            && x.bus as usize == i
                            && x.bus == r.bus
                            && *written <= x.write.len()
                            && if *read {
                                r.bytes.len() < x.read as usize
                            } else {
                                *addressing || *written < x.write.len()
                            }
                    }
                }
        })
    }
}
impl Host {
    pub(super) fn busy(&self, i: usize) -> bool {
        self.slots[i].is_some()
    }
}
