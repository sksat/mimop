use super::*;
impl Line {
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
                Some(Address(m.target_address() as u8, self.reading))
            }
            Address(..) | Write(_) if response == Reply::Nack => {
                self.abort = if matches!(event, Address(..)) {
                    ABRT_7B_ADDR_NOACK
                } else {
                    ABRT_TXDATA_NOACK
                };
                Some(Stop)
            }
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
                if self.abort & (ABRT_7B_ADDR_NOACK | ABRT_TXDATA_NOACK) != 0 {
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
