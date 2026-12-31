use super::*;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Master {
    pub next: Option<Event>,
    pub reading: bool,
    pub(super) abort: u32,
    pub(super) low: bool,
    pub(super) selected: bool,
    pub(super) prefix: bool,
}
impl Master {
    fn reject(&mut self, source: u32) -> Option<Event> {
        self.abort = source;
        Some(Stop)
    }

    pub(super) fn command(&mut self, m: &I2c) -> Option<Event> {
        if m.enable & ENABLE_ABORT != 0 {
            return Some(Stop);
        }
        let cmd = m.peek_cmd()?;
        let restart = match cmd {
            Cmd::Read(r) => r.restart,
            Cmd::Write(w) => w.restart,
        };
        let read = matches!(cmd, Cmd::Read(_));
        if read && m.general() {
            return self.reject(ABRT_GCALL_READ);
        }
        if read && m.con & CON_10BIT_MASTER != 0 && !m.restart_enabled() {
            return self.reject(ABRT_10B_RD_NORSTRT);
        }
        if restart || self.reading != read {
            self.reading = read;
            Some(if m.restart_enabled() { Restart } else { Stop })
        } else {
            Some(data(cmd))
        }
    }
    pub(super) fn controller(
        &mut self,
        m: &mut I2c,
        event: Event,
        response: Reply,
    ) -> Option<Event> {
        match event {
            Start | Restart => {
                m.raw_latched |= INT_ACTIVITY | INT_START_DET;
                if event == Start {
                    self.selected = false;
                    if m.start_byte() {
                        if !m.restart_enabled() {
                            return self.reject(ABRT_SBYTE_NORSTRT);
                        }
                        self.prefix = true;
                        return Some(Address(0, true));
                    }
                }
                if m.general() {
                    if self.reading {
                        return self.reject(ABRT_GCALL_READ);
                    }
                    return Some(Address(0, false));
                }
                if m.con & CON_10BIT_MASTER != 0 {
                    if self.reading && !m.restart_enabled() {
                        return self.reject(ABRT_10B_RD_NORSTRT);
                    }
                    return Some(Address(
                        0x78 | (m.target_address() >> 8) as u8,
                        self.selected && self.reading,
                    ));
                }
                Some(Address(m.target_address() as u8 & 127, self.reading))
            }
            Address(..) if self.prefix => {
                self.prefix = false;
                if response == Reply::Ack {
                    self.reject(ABRT_SBYTE_ACKDET)
                } else {
                    Some(Restart)
                }
            }
            Address(..) if response == Reply::Nack => self.reject(if m.general() {
                ABRT_GCALL_NOACK
            } else if m.con & CON_10BIT_MASTER != 0 {
                ABRT_10ADDR1_NOACK
            } else {
                ABRT_7B_ADDR_NOACK
            }),
            Address(_, false) if !m.general() && m.con & CON_10BIT_MASTER != 0 => {
                self.low = true;
                Some(Write(m.target_address() as u8))
            }
            Write(_) if self.low => {
                self.low = false;
                if response == Reply::Nack {
                    return self.reject(ABRT_10ADDR2_NOACK);
                }
                self.selected = true;
                if self.reading {
                    Some(Restart)
                } else {
                    m.peek_cmd().map(data).or(Some(Stop))
                }
            }
            Write(_) if response == Reply::Nack => self.reject(ABRT_TXDATA_NOACK),
            Address(..) => m.peek_cmd().map(data).or(Some(Stop)),
            Read => {
                if let Reply::Byte(byte) = response {
                    m.inject_rx(byte)
                }
                let ack = matches!(m.peek_cmd(),Some(Cmd::Read(r)) if !r.stop)
                    && !matches!(
                        m.tx_fifo.get(1),
                        Some(Cmd::Write(_) | Cmd::Read(ReadRequest { restart: true, .. }))
                    );
                Some(Ack(ack))
            }
            Write(_) | Ack(_) => {
                let Some(cmd) = m.tx_fifo.pop_front() else {
                    return Some(Stop);
                };
                let stop = match cmd {
                    Cmd::Read(r) => r.stop,
                    Cmd::Write(w) => w.stop,
                };
                if stop { Some(Stop) } else { self.command(m) }
            }
            Stop => {
                m.set_stop_det();
                if m.enable & ENABLE_ABORT != 0 {
                    self.abort |= ABRT_USER_ABRT
                }
                // Exclude the failed command from TX_FLUSH_CNT. Keep TX_EMPTY
                // low until the SDK can observe the abort and STOP together.
                if self.abort & !ABRT_USER_ABRT != 0 {
                    m.tx_fifo.pop_front();
                }
                if self.abort != 0 {
                    m.abort_fifo(std::mem::take(&mut self.abort));
                    m.enable &= !ENABLE_ABORT;
                }
                if let Some(cmd) = m.peek_cmd() {
                    self.reading = matches!(cmd, Cmd::Read(_));
                    Some(Start)
                } else {
                    m.activity = false;
                    None
                }
            }
        }
    }
}

fn data(cmd: Cmd) -> Event {
    match cmd {
        Cmd::Write(w) => Write(w.data),
        Cmd::Read(_) => Read,
    }
}
