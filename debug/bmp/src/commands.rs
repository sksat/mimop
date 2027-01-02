use super::*;
const AP_ACCESS: u32 = 0x100;
const AP_OFFSET_MASK: u32 = 0xff;
impl<T: DapTarget, R: Read, W: Write> BmpServer<T, R, W> {
    /// Handle a parsed BMP command (content between `!` and `#`).
    pub fn handle_command(&mut self, cmd: &[u8]) -> Vec<u8> {
        self.dap.fault = false;
        if cmd.len() < 2 {
            return b"0".to_vec(); // Error response
        }

        if (cmd[0] == b'J' || cmd.starts_with(b"HJ"))
            && let Some(v) = self.sys.jtag(cmd)
        {
            return format!("{v:x}").into_bytes();
        }
        match (cmd[0], cmd[1]) {
            // GA — Handshake: return version string
            (b'G', b'A') => b"mimop BMP emulator v0.1".to_vec(),

            // HC — High-level check: return protocol version
            // V3: ADIv5 always available (no GetAccelerators check needed)
            (b'H', b'C') => b"3".to_vec(),

            // GV — Get voltage: return target voltage in mV
            (b'G', b'V') => b"3300".to_vec(),

            // Gf — Get speed in kHz
            (b'G', b'f') => b"4000".to_vec(),

            // GF — Set speed in Hz (ignore, return OK)
            (b'G', b'F') => b"1".to_vec(),

            // GZ — Set nRST (1=assert reset, 0=deassert)
            (b'G', b'Z') => {
                if cmd.get(2) == Some(&b'1') {
                    // Assert reset: halt the core and reset system state
                    self.sys.reset();
                } else {
                    // Deassert reset: core remains halted (debugger will
                    // resume explicitly via DHCSR C_HALT=0)
                }
                b"1".to_vec()
            }

            // GP — Set power (ignore)
            (b'G', b'P') => b"1".to_vec(),

            // GE — Target clock output (ignore)
            (b'G', b'E') => b"1".to_vec(),

            // SS — SWD init (accept, emulator is always "SWD connected")
            (b'S', b'S') => {
                self.dap.swd_bits.clear();
                self.dap.swd_response.clear();
                b"1".to_vec()
            }

            // So — SWD output (write bits to target)
            (b'S', b'o') => self.handle_swd_out(cmd),

            // Si — SWD input (read bits from target)
            (b'S', b'i') => self.handle_swd_in(cmd),

            // SO — SWD output with parity
            (b'S', b'O') => self.handle_swd_out(cmd),

            // SI — SWD input with parity
            (b'S', b'I') => self.handle_swd_in(cmd),

            // JS — JTAG init (accept)
            (b'J', b'S') => b"1".to_vec(),

            // JR — JTAG reset (accept)
            (b'J', b'R') => b"1".to_vec(),

            // Hd — DP read
            (b'H', b'd') | (b'A', b'd') => self.handle_dp_read(cmd),

            // HL — Raw DAP access
            (b'H', b'L') | (b'A', b'R') => self.handle_raw_access(cmd),

            // Ha — AP read
            (b'H', b'a') | (b'A', b'a') => self.handle_ap_read(cmd),

            // HA — AP write (with params) or GetAccelerators (no params, V4)
            (b'H', b'A') | (b'A', b'A') => {
                if cmd.len() == 2 {
                    // GetAccelerators: return bitmask with bit 0 = ADIv5 support
                    b"1".to_vec()
                } else {
                    self.handle_ap_write(cmd)
                }
            }

            // HM — Memory read (V0P/V1), Am — Memory read (V3+)
            (b'H', b'M') | (b'A', b'm') => self.handle_mem_read(cmd),

            // Hm — Memory write (V0P/V1), AM — Memory write (V3+)
            (b'H', b'm') | (b'A', b'M') => self.handle_mem_write(cmd),

            // Unknown command
            _ => {
                eprintln!(
                    "BMP: unknown command: {:?} ({})",
                    String::from_utf8_lossy(cmd),
                    cmd.len()
                );
                b"0".to_vec()
            }
        }
    }

    // -- DAP register helpers --

    fn handle_dp_read(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: Hd[index]ff<addr> or Ad[index]ff<addr>
        let is_v3 = cmd[0] == b'A';
        let params = &cmd[2..];
        let addr = if params.len() >= 8 {
            parse_hex_u32(&params[4..8]).unwrap_or(0) as u16
        } else {
            return b"0".to_vec();
        };

        let value = self.dp_read(addr);
        // V3+ uses big-endian byte order (probe-rs does u32::from_be)
        let wire_value = if is_v3 { value.to_be() } else { value };
        format!("{:08x}", wire_value).into_bytes()
    }

    fn handle_raw_access(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: HL[index]<rnw><addr><value> or AR[index]<rnw><addr><value>
        let params = &cmd[2..];
        if params.len() < 16 {
            return b"0".to_vec();
        }
        let _index = parse_hex_u32(&params[0..2]).unwrap_or(0);
        let rnw = parse_hex_u32(&params[2..4]).unwrap_or(0);
        let addr = parse_hex_u32(&params[4..8]).unwrap_or(0);
        let value = parse_hex_u32(&params[8..16]).unwrap_or(0);

        if rnw == 1 {
            if addr & AP_ACCESS != 0 {
                return format!("{:08x}", self.selected_read(addr as u16 & REGISTER_MASK))
                    .into_bytes();
            }
            let result = self.dp_read(addr as u16);
            format!("{:08x}", result).into_bytes()
        } else {
            if addr & AP_ACCESS != 0 {
                self.selected_write(addr as u16 & REGISTER_MASK, value)
            } else {
                self.dp_write(addr as u16, value)
            }
            b"0".to_vec()
        }
    }

    fn handle_ap_read(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: Ha[index]<apsel><addr> (V0P) or Aa[index]<apsel><addr> (V3+)
        let is_v3 = cmd[0] == b'A';
        let params = &cmd[2..];
        if params.len() < 6 {
            return b"0".to_vec();
        }
        let (apsel, addr) = if params.len() >= 8 {
            // V1+/V3+: index(2) + apsel(2) + addr(4)
            let apsel = parse_hex_u32(&params[2..4]).unwrap_or(0);
            let addr = parse_hex_u32(&params[4..8]).unwrap_or(0);
            (apsel, addr)
        } else {
            // V0P: apsel(2) + addr(4)
            let apsel = parse_hex_u32(&params[0..2]).unwrap_or(0);
            let addr = parse_hex_u32(&params[2..6]).unwrap_or(0);
            (apsel, addr)
        };

        let reg_addr = (addr & AP_OFFSET_MASK) as u16;
        let value = self.ap_read(apsel, reg_addr);
        // V3+ uses big-endian byte order for AP values
        let wire_value = if is_v3 { value.to_be() } else { value };
        format!("{:08x}", wire_value).into_bytes()
    }

    fn handle_ap_write(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: HA[index]<apsel><addr><value> (V0P/V1) or AA[index]<apsel><addr><value> (V3+)
        let is_v3 = cmd[0] == b'A';
        let params = &cmd[2..];
        if params.len() < 14 {
            return b"0".to_vec();
        }
        let (apsel, addr, wire_value) = if params.len() >= 16 {
            // V1+/V3+: index(2) + apsel(2) + addr(4) + value(8)
            (
                parse_hex_u32(&params[2..4]).unwrap_or(0),
                parse_hex_u32(&params[4..8]).unwrap_or(0),
                parse_hex_u32(&params[8..16]).unwrap_or(0),
            )
        } else {
            // V0P: apsel(2) + addr(4) + value(8)
            (
                parse_hex_u32(&params[0..2]).unwrap_or(0),
                parse_hex_u32(&params[2..6]).unwrap_or(0),
                parse_hex_u32(&params[6..14]).unwrap_or(0),
            )
        };

        // V3+ sends AP values in big-endian
        let value = if is_v3 {
            u32::from_be(wire_value)
        } else {
            wire_value
        };
        let reg_addr = (addr & AP_OFFSET_MASK) as u16;
        self.ap_write(apsel, reg_addr, value);
        b"0".to_vec() // Success
    }

    fn handle_mem_read(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: HM[index][apsel]<csw><offset><count>
        let params = &cmd[2..];
        if params.len() < 28 {
            return b"0".to_vec();
        }
        // V1+: index(2) + apsel(2) + csw(8) + offset(8) + count(8)
        let csw = parse_hex_u32(&params[4..12]).unwrap_or(0);
        let offset = parse_hex_u32(&params[12..20]).unwrap_or(0);
        let count = parse_hex_u32(&params[20..28]).unwrap_or(0) as usize;

        let ap = parse_hex_u8(&params[2..4]).unwrap_or(0);
        if count > 65536 || offset.checked_add(count.saturating_sub(1) as u32).is_none() {
            self.fail();
            return vec![];
        }
        let mut data = vec![0; count];
        if !self.transfer(ap, csw, offset, &mut data, false) {
            return vec![];
        }
        data.iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .into_bytes()
    }
    fn handle_mem_write(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: Hm[index][apsel]<csw><align><offset><count><hex_data>
        let params = &cmd[2..];
        if params.len() < 30 {
            return b"0".to_vec();
        }
        // V1+: index(2) + apsel(2) + csw(8) + align(2) + offset(8) + count(8) + data
        let csw = parse_hex_u32(&params[4..12]).unwrap_or(0);
        let offset = parse_hex_u32(&params[14..22]).unwrap_or(0);
        let count = parse_hex_u32(&params[22..30]).unwrap_or(0) as usize;
        let hex_data = &params[30..];

        let mut data = Vec::with_capacity(count.min(hex_data.len() / 2));
        for i in 0..count {
            if i * 2 + 2 > hex_data.len() {
                break;
            }
            if let Some(b) = parse_hex_u8(&hex_data[i * 2..i * 2 + 2]) {
                data.push(b);
            }
        }

        let ap = parse_hex_u8(&params[2..4]).unwrap_or(0);
        if data.len() != count || offset.checked_add(count.saturating_sub(1) as u32).is_none() {
            self.fail();
        } else {
            self.transfer(ap, csw, offset, &mut data, true);
        }
        b"0".to_vec()
    }
}
