use super::*;
const HEADER_BITS: usize = 8;
const DATA_BITS: usize = u32::BITS as usize;
const WRITE_BITS: usize = 1 + DATA_BITS + 1;
impl<T: DapTarget, R: Read, W: Write> BmpServer<T, R, W> {
    // -- SWD wire-level emulation --

    /// Handle SWD output command: `So<length><value>` or `SO<length><value>`
    ///
    /// Accumulates output bits and tries to parse SWD frames.
    /// SWD frames: [Start=1][APnDP][RnW][A2][A3][Parity][Stop=0][Park=1]
    /// followed by turnaround + ACK (for reads) or turnaround + ACK + DATA + parity (for writes).
    pub(super) fn handle_swd_out(&mut self, cmd: &[u8]) -> Vec<u8> {
        // On Output (So), discard any leftover Input response bits.
        // probe-rs absorbs trailing turnaround/parity bits via
        // accumulator_length -= 2, so they are never read via Si.
        self.dap.swd_response.clear();

        let params = &cmd[2..];
        if params.len() < 2 {
            return b"0".to_vec();
        }
        let length = parse_hex_u32(&params[0..2]).unwrap_or(0) as usize;
        let value = if params.len() > 2 {
            parse_hex_u64(&params[2..]).unwrap_or(0)
        } else {
            0
        };

        // Accumulate bits (LSB first)
        for i in 0..length.min(u64::BITS as usize) {
            self.dap.swd_bits.push((value >> i) & 1 != 0);
        }

        // Try to parse SWD request from accumulated bits
        self.try_process_swd_request();

        b"1".to_vec()
    }

    /// Handle SWD input command: `Si<length>` or `SI<length>`
    ///
    /// Returns accumulated response bits from previous SWD processing.
    pub(super) fn handle_swd_in(&mut self, cmd: &[u8]) -> Vec<u8> {
        let params = &cmd[2..];
        let length = parse_hex_u32(&params[0..2.min(params.len())]).unwrap_or(0) as usize;

        // Collect response bits into a value (LSB first)
        let mut value: u64 = 0;
        for i in 0..length.min(u64::BITS as usize) {
            if let Some(bit) = self.dap.swd_response.first().copied() {
                self.dap.swd_response.remove(0);
                if bit {
                    value |= 1 << i;
                }
            }
            // If no response bits, return 0 (idle)
        }

        format!("{:x}", value).into_bytes()
    }

    /// Try to parse and process an SWD request from accumulated bits.
    ///
    /// SWD request header (8 bits):
    ///   [0] Start = 1
    ///   [1] APnDP (0=DP, 1=AP)
    ///   [2] RnW (0=Write, 1=Read)
    ///   [3] A[2]
    ///   [4] A[3]
    ///   [5] Parity
    ///   [6] Stop = 0
    ///   [7] Park = 1
    fn try_process_swd_request(&mut self) {
        // First, try to complete any pending write
        if let PendingSwd::AwaitWriteData { ap_ndp, addr } = self.dap.pending_swd.clone() {
            // Need turnaround(1) + data(32) + parity(1) = 34 bits
            if self.dap.swd_bits.len() >= WRITE_BITS {
                self.dap.swd_bits.remove(0); // turnaround
                let mut value: u32 = 0;
                for i in 0..DATA_BITS {
                    if self.dap.swd_bits[i] {
                        value |= 1 << i;
                    }
                }
                self.dap.swd_bits.drain(0..DATA_BITS);
                if !self.dap.swd_bits.is_empty() {
                    self.dap.swd_bits.remove(0); // parity
                }

                if ap_ndp {
                    self.selected_write(addr, value);
                } else {
                    self.dp_write(addr, value);
                }
                self.dap.pending_swd = PendingSwd::None;
                // Don't return — continue parsing remaining bits in swd_bits
                // (batched transfers may have the next header already queued)
            } else {
                return; // Wait for more data bits
            }
        }

        // Parse new SWD frames from accumulated bits
        while self.dap.swd_bits.len() >= HEADER_BITS {
            // Count leading 1s
            let leading_ones = self.dap.swd_bits.iter().take_while(|&&b| b).count();

            // Line reset (8+ consecutive 1s) — skip all leading 1s.
            // SWD spec requires 50+ for line reset, but we accept 8+ to also
            // consume partial resets and dormant-wake sequences.
            if leading_ones >= 8 {
                self.dap.swd_bits.drain(0..leading_ones);
                continue;
            }

            // Skip idle cycles (leading 0s) and non-header bits
            if !self.dap.swd_bits[0] {
                self.dap.swd_bits.remove(0);
                continue;
            }

            let start = self.dap.swd_bits[0];
            let stop = self.dap.swd_bits[6];
            let park = self.dap.swd_bits[7];

            // Valid SWD header: Start=1, Stop=0, Park=1
            if !(start && !stop && park) {
                self.dap.swd_bits.remove(0); // Skip invalid bit
                continue;
            }

            let ap_ndp = self.dap.swd_bits[1];
            let rnw = self.dap.swd_bits[2];
            let a2 = self.dap.swd_bits[3];
            let a3 = self.dap.swd_bits[4];
            let addr = ((a3 as u16) << 3) | ((a2 as u16) << 2);

            // Consume the 8-bit header
            self.dap.swd_bits.drain(0..HEADER_BITS);

            // TARGETSEL write: DP write to addr 0x0C, no ACK
            // Used for SWD multidrop DP selection
            if !rnw && !ap_ndp && addr == DP_RDBUFF_TARGETSEL {
                // No ACK for TARGETSEL. Consume turnaround + 32 data + parity.
                if self.dap.swd_bits.len() >= WRITE_BITS {
                    self.dap.swd_bits.remove(0); // turnaround
                    let mut targetsel: u32 = 0;
                    for i in 0..DATA_BITS {
                        if self.dap.swd_bits[i] {
                            targetsel |= 1 << i;
                        }
                    }
                    self.dap.swd_bits.drain(0..DATA_BITS);
                    if !self.dap.swd_bits.is_empty() {
                        self.dap.swd_bits.remove(0); // parity
                    }
                    self.dap.current_targetsel = targetsel;
                } else {
                    // Save pending and wait for data
                    self.dap.pending_swd = PendingSwd::AwaitWriteData { ap_ndp, addr };
                    return;
                }
                continue;
            }

            if ap_ndp && self.dap.ctrl & STICKYERR != 0 {
                self.dap
                    .swd_response
                    .extend_from_slice(&[false, false, true]);
                return;
            }
            if rnw {
                // Read: prepare ACK + DATA + parity
                let value = if ap_ndp {
                    let posted = self.dap.rdbuff;
                    self.selected_read(addr);
                    posted
                } else {
                    self.dp_read(addr)
                };

                // ACK OK (3 bits, LSB first: 1,0,0) — no turnaround.
                // probe-rs BMP backend's perform_swdio_transfer absorbs
                // turnaround via accumulator_length -= 2. parse_swd_response
                // expects ACK as the first 3 bits, not turnaround+ACK.
                self.dap
                    .swd_response
                    .extend_from_slice(&[true, false, false]);

                // DATA (32 bits, LSB first) + parity
                let mut parity = false;
                for i in 0..DATA_BITS {
                    let bit = (value >> i) & 1 != 0;
                    self.dap.swd_response.push(bit);
                    parity ^= bit;
                }
                self.dap.swd_response.push(parity);
            } else {
                // Write: ACK only (3 bits, no turnaround).
                // probe-rs BMP backend sends Si03 for write ACK and absorbs
                // turnaround bits locally (accumulator_length -= 2 on
                // Input→Output transition in perform_swdio_transfer).
                self.dap
                    .swd_response
                    .extend_from_slice(&[true, false, false]);

                // Try to consume write data if already available
                if self.dap.swd_bits.len() >= WRITE_BITS {
                    // turnaround + 32 data + parity already buffered
                    self.dap.swd_bits.remove(0); // turnaround
                    let mut value: u32 = 0;
                    for i in 0..DATA_BITS {
                        if self.dap.swd_bits[i] {
                            value |= 1 << i;
                        }
                    }
                    self.dap.swd_bits.drain(0..DATA_BITS);
                    if !self.dap.swd_bits.is_empty() {
                        self.dap.swd_bits.remove(0); // parity
                    }

                    if ap_ndp {
                        self.selected_write(addr, value);
                    } else {
                        self.dp_write(addr, value);
                    }
                } else {
                    // Data not yet available — save pending state
                    self.dap.pending_swd = PendingSwd::AwaitWriteData { ap_ndp, addr };
                    return;
                }
            }
        }
    }
}
