//! Glasgow probe-rs,v01. Each COBS destination carries an independent byte stream.
use super::dap::DP_RDBUFF_TARGETSEL;
use super::*;

pub(super) fn decode(mut input: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some((&code, rest)) = input.split_first() {
        let Some((chunk, next)) = rest.split_at_checked(usize::from(code).wrapping_sub(1)) else {
            return Err("invalid COBS length".into());
        };
        out.extend(chunk);
        if code != 255 && !next.is_empty() {
            out.push(0)
        }
        input = next;
    }
    Ok(out)
}
pub(super) fn encode(data: &[u8]) -> Vec<u8> {
    let mut out = vec![1];
    let mut code = 0;
    for &b in data {
        if b != 0 {
            out.push(b);
            out[code] += 1;
        }
        if b == 0 || out[code] == 255 {
            code = out.len();
            out.push(1)
        }
    }
    out.push(0);
    out
}

impl<T: DapTarget + DebugExecution, R: Read, W: Write> BmpServer<T, R, W> {
    pub fn run_glasgow(&mut self) -> Result<(), String> {
        let mut streams = [vec![], vec![]];
        let mut divisor = 47u16;
        let mut frame = vec![];
        let mut bytes = [0; 8192];
        loop {
            let n = match self.reader.read(&mut bytes) {
                Ok(0)
                    if !frame.is_empty()
                        || streams.iter().any(|s| !s.is_empty())
                        || self.target_low.is_some() =>
                {
                    return Err("truncated Glasgow request".into());
                }
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if !self.poll() {
                        std::thread::sleep(std::time::Duration::from_micros(50))
                    }
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            for &b in &bytes[..n] {
                if b != 0 {
                    if frame.len() >= 1 << 20 {
                        return Err("oversize Glasgow packet".into());
                    }
                    frame.push(b);
                    continue;
                }
                let data = decode(&frame)?;
                frame.clear();
                let Some((&dest, payload)) = data.split_first() else {
                    continue;
                };
                let stream = streams
                    .get_mut(dest as usize)
                    .ok_or("unknown Glasgow endpoint")?;
                stream.extend_from_slice(payload);
                let mut reply = vec![dest];
                let mut pos = 0;
                while let Some(&cmd) = stream.get(pos) {
                    let len = match (dest, cmd) {
                        (0, 0x12) => 3,
                        (0, _) => 1,
                        (1, 0x20..=0x3f) => 5,
                        (1, 0..=15) => {
                            if cmd & 2 == 0 {
                                5
                            } else {
                                1
                            }
                        }
                        _ => return Err("invalid Glasgow command".into()),
                    };
                    let Some(req) = stream.get(pos..pos + len) else {
                        break;
                    };
                    pos += len;
                    if dest == 0 {
                        match cmd {
                            0 => reply.extend(b"probe-rs,v01"),
                            16 => reply.extend(48_000_000u32.to_le_bytes()),
                            17 => reply.extend(divisor.to_le_bytes()),
                            18 => divisor = u16::from_le_bytes([req[1], req[2]]),
                            32 => self.sys.reset(),
                            33 => {}
                            _ => return Err("unknown root command".into()),
                        }
                    } else {
                        let value = req[1..]
                            .try_into()
                            .map(u32::from_le_bytes)
                            .unwrap_or_default();
                        if cmd >= 32 {
                            self.sequence((cmd - 1) % 32 + 1, value)?;
                        } else {
                            self.swd_transfer(cmd, value, &mut reply)
                        }
                    }
                }
                stream.drain(..pos);
                if reply.len() > 1 {
                    self.writer
                        .write_all(&encode(&reply))
                        .and_then(|_| self.writer.flush())
                        .map_err(|e| e.to_string())?;
                }
                self.poll();
            }
        }
    }
}

impl<T: DapTarget> Dap<T> {
    fn swd_transfer(&mut self, cmd: u8, value: u32, reply: &mut Vec<u8>) {
        let a = u16::from(cmd & 12);
        if self.target_low.is_some() {
            reply.push(0x20);
            self.target_low = None;
            return;
        }
        if cmd & 1 != 0 && self.sys.wait() {
            reply.push(0x12);
            return;
        }
        // AP accesses are posted: the DP accepts them, and the error shows up in
        // CTRL/STAT and as the FAULT response to the next AP or RDBUFF transfer
        // (ADIv5.2 B4.2).
        if (cmd & 1 != 0 || cmd & 3 == 2 && a == DP_RDBUFF_TARGETSEL)
            && self.dap.ctrl & STICKYERR != 0
        {
            reply.push(0x14);
            return;
        }
        let posted = self.dap.rdbuff;
        let result = match cmd & 3 {
            0 => {
                self.dp_write(a, value);
                None
            }
            1 => {
                self.selected_write(a, value);
                None
            }
            2 => Some(self.dp_read(a)),
            _ => {
                self.dap.rdbuff = self.selected_read(a);
                Some(posted)
            }
        };
        if let Some(word) = result {
            reply.push(1);
            reply.extend(word.to_le_bytes())
        } else {
            reply.push(0x11)
        }
    }
    fn sequence(&mut self, len: u8, value: u32) -> Result<(), String> {
        // probe-rs splits the unacknowledged 48-clock TARGETSEL into two commands.
        if let Some(low) = self.target_low.take() {
            if len != 16 {
                return Err("short TARGETSEL".into());
            }
            let frame = u64::from(low) | (u64::from(value) << 32);
            let sel = (frame >> 13) as u32;
            if (frame >> 45) & 1 != u64::from(sel.count_ones() & 1) {
                return Err("TARGETSEL parity".into());
            }
            if sel & 0x0fff_ffff != T::TARGETID || !matches!(sel >> 28, 0 | 1 | 15) {
                return Err("unknown TARGETSEL".into());
            }
            self.dp_write(12, sel);
        } else if len == 32 && value & 0x1fff == 0x1f99 {
            self.target_low = Some(value)
        }
        Ok(())
    }
}
