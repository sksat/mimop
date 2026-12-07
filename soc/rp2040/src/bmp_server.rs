//! Black Magic Probe (BMP) remote protocol server for RP2040 emulator.
//!
//! Implements the BMP remote wire protocol over TCP so that probe-rs can
//! connect to the emulator as if it were a real BMP debug probe.
//!
//! Protocol: `!<cmd><params>#` → `&<response>#`
//! Connection: TCP, specified as `--probe 1d50:6018:<host>:<port>` in probe-rs.
//!
//! References:
//! - probe-rs: probe-rs/src/probe/blackmagic/mod.rs (RemoteCommand, send/recv)
//! - BMP firmware: blackmagic-debug/blackmagic (src/remote.c)
//!
//! Phase G-7.

use std::io::{BufReader, BufWriter, Read, Write};
use std::net::TcpListener;

use essiun_core::arm::core_debug::{self, DcrsrAction};
use essiun_core::debug::DebugTarget;

use crate::system::Rp2040System;

/// BMP remote protocol response start/end markers.
const RESPONSE_START: u8 = b'&';
const RESPONSE_END: u8 = b'#';

/// RP2040 ARM DAP identifiers (same as probe_adapter.rs).
const DP_DPIDR: u32 = 0x2BA0_1477;
/// RP2040 TARGETID: designer=ARM(0x23B), part=0x1002, revision=0x0
const DP_TARGETID: u32 = 0x0100_2927;
const MEM_AP_IDR: u32 = 0x0477_0001;
const MEM_AP_BASE: u32 = 1;
const MEM_AP_CFG: u32 = 0;

/// Pending SWD write state — header parsed, awaiting data bits.
#[derive(Debug, Clone, Default)]
enum PendingSwd {
    #[default]
    None,
    /// Write header parsed, waiting for turnaround + 32 data bits + parity.
    AwaitWriteData { ap_ndp: bool, addr: u16 },
}

/// DAP register state.
#[derive(Debug)]
struct DapState {
    select: u32,
    /// CSW register. Default: DeviceEn=1, AddrInc=Single, Size=Word.
    csw: u32,
    tar: u32,
    /// Currently selected DP (TARGETSEL value, 0 = default/core0).
    current_targetsel: u32,
    /// Accumulated SWD output bits (for reconstructing SWD frames).
    swd_bits: Vec<bool>,
    /// Pending SWD input bits to return on next Si command.
    swd_response: Vec<bool>,
    /// Pending SWD write (header parsed, data not yet received).
    pending_swd: PendingSwd,
    /// Whether the target is running (not halted).
    running: bool,
}

impl Default for DapState {
    fn default() -> Self {
        Self {
            select: 0,
            // CSW: DeviceEn(bit6)=1, AddrInc(bits5:4)=Single(1), Size(bits2:0)=Word(2)
            csw: (1 << 6) | (1 << 4) | 2,
            tar: 0,
            current_targetsel: 0,
            swd_bits: Vec::new(),
            swd_response: Vec::new(),
            pending_swd: PendingSwd::None,
            running: false,
        }
    }
}

/// Run a BMP remote server on the given port.
///
/// Blocks until the client disconnects or an error occurs.
/// Returns the final system state.
pub fn run_bmp_server(sys: Rp2040System, port: u16) -> Result<Rp2040System, String> {
    let addr = format!("127.0.0.1:{}", port);
    eprintln!("BMP: waiting for connection on {}...", addr);
    eprintln!(
        "BMP: connect with: probe-rs run --probe 1d50:6018:{} firmware.elf",
        addr
    );

    let listener = TcpListener::bind(&addr).map_err(|e| format!("BMP bind: {}", e))?;
    let (stream, peer) = listener
        .accept()
        .map_err(|e| format!("BMP accept: {}", e))?;
    eprintln!("BMP: connected from {}", peer);

    // Set non-blocking for interleaving command processing with execution
    stream
        .set_nonblocking(true)
        .map_err(|e| format!("BMP nonblocking: {}", e))?;

    let reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|e| format!("BMP clone: {}", e))?,
    );
    let writer = BufWriter::new(stream);

    let mut server = BmpServer {
        sys,
        reader,
        writer,
        dap: DapState::default(),
    };

    match server.run() {
        Ok(()) => {
            eprintln!("BMP: client disconnected");
            Ok(server.sys)
        }
        Err(e) => {
            eprintln!("BMP: error: {}", e);
            for warning in server.sys.lenient_mmio_warnings() {
                eprintln!("warning: {warning}");
            }
            Err(e)
        }
    }
}

struct BmpServer<R: Read, W: Write> {
    sys: Rp2040System,
    reader: BufReader<R>,
    writer: BufWriter<W>,
    dap: DapState,
}

impl<R: Read, W: Write> BmpServer<R, W> {
    /// Small batch size for interleaving execution with command processing.
    /// 1000 ticks = 8µs at 125MHz. Responsive enough for probe-rs polling.
    const EXEC_BATCH: u64 = 1000;

    fn run(&mut self) -> Result<(), String> {
        let mut rx_buf = Vec::new();
        let mut in_command = false;

        loop {
            // Try to read available bytes (non-blocking)
            let mut byte = [0u8; 1];
            loop {
                match self.reader.read(&mut byte) {
                    Ok(0) => return Ok(()), // Connection closed
                    Ok(_) => {
                        match byte[0] {
                            b'+' | b'-' => continue, // ACK/NACK
                            b'!' => {
                                in_command = true;
                                rx_buf.clear();
                            }
                            b'#' if in_command => {
                                in_command = false;
                                let cmd = std::mem::take(&mut rx_buf);
                                if !cmd.is_empty() {
                                    let response = self.handle_command(&cmd);
                                    if let Err(e) = self.send_response(&response) {
                                        return Err(format!("write error: {}", e));
                                    }
                                }
                            }
                            _ if in_command => rx_buf.push(byte[0]),
                            _ => {} // Ignore bytes outside command frame
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        break; // No more data available, run emulation
                    }
                    Err(_) => return Ok(()), // Connection error
                }
            }

            // If target is running (not halted), execute a small batch.
            // Check FPB hardware breakpoints after each step — real
            // Cortex-M checks FPB during instruction fetch.
            if self.dap.running {
                for _ in 0..Self::EXEC_BATCH {
                    // FPB breakpoint check (before executing the instruction)
                    if self.sys.fpb.matches(self.sys.core0.cpu.pc) {
                        self.sys.halt(0);
                        self.dap.running = false;
                        break;
                    }
                    if self.sys.step_one().is_none() {
                        self.dap.running = false;
                        break;
                    }
                }
            } else {
                // Target halted and no incoming data — sleep briefly to avoid busy-spin.
                // 1ms matches probe-rs' own polling interval for halted targets.
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    /// Send `&K<data>#` success response.
    fn send_response(&mut self, data: &[u8]) -> Result<(), String> {
        self.writer
            .write_all(&[RESPONSE_START, b'K'])
            .map_err(|e| e.to_string())?;
        self.writer.write_all(data).map_err(|e| e.to_string())?;
        self.writer
            .write_all(&[RESPONSE_END])
            .map_err(|e| e.to_string())?;
        self.writer.flush().map_err(|e| e.to_string())
    }

    /// Handle a parsed BMP command (content between `!` and `#`).
    fn handle_command(&mut self, cmd: &[u8]) -> Vec<u8> {
        eprintln!("BMP cmd: {:?}", String::from_utf8_lossy(cmd));
        if cmd.len() < 2 {
            return b"0".to_vec(); // Error response
        }

        match (cmd[0], cmd[1]) {
            // GA — Handshake: return version string
            (b'G', b'A') => b"essiun BMP emulator v0.1".to_vec(),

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
                    self.sys.halt(0);
                    self.sys.reset();
                    self.dap.running = false;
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
            // Read — return 32-bit value as hex
            let result = self.dap_read(addr);
            format!("{:08x}", result).into_bytes()
        } else {
            // Write — return 0 for success
            self.dap_write(addr, value);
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

        let reg_addr = (addr & 0xFF) as u16;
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
        let reg_addr = (addr & 0xFF) as u16;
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
        let offset = parse_hex_u32(&params[12..20]).unwrap_or(0);
        let count = parse_hex_u32(&params[20..28]).unwrap_or(0) as usize;

        // Read word-by-word to route CoreDebug/FPB addresses
        let mut hex = Vec::with_capacity(count * 2);
        let mut addr = offset;
        let mut remaining = count;
        while remaining > 0 {
            if remaining >= 4 && addr.is_multiple_of(4) && self.is_debug_reg(addr) {
                let value = self.read_debug_reg(addr);
                for b in &value.to_le_bytes() {
                    hex.extend_from_slice(format!("{:02x}", b).as_bytes());
                }
                addr += 4;
                remaining -= 4;
            } else {
                // Bulk read for non-debug-reg addresses
                let chunk = remaining;
                let mut data = vec![0u8; chunk];
                self.sys.read_memory(addr, &mut data);
                for b in &data {
                    hex.extend_from_slice(format!("{:02x}", b).as_bytes());
                }
                break;
            }
        }
        hex
    }

    fn handle_mem_write(&mut self, cmd: &[u8]) -> Vec<u8> {
        // Format: Hm[index][apsel]<csw><align><offset><count><hex_data>
        let params = &cmd[2..];
        if params.len() < 30 {
            return b"0".to_vec();
        }
        // V1+: index(2) + apsel(2) + csw(8) + align(2) + offset(8) + count(8) + data
        let offset = parse_hex_u32(&params[14..22]).unwrap_or(0);
        let count = parse_hex_u32(&params[22..30]).unwrap_or(0) as usize;
        let hex_data = &params[30..];

        let mut data = Vec::with_capacity(count);
        for i in 0..count {
            if i * 2 + 2 > hex_data.len() {
                break;
            }
            if let Some(b) = parse_hex_u8(&hex_data[i * 2..i * 2 + 2]) {
                data.push(b);
            }
        }

        // Write word-by-word to route CoreDebug/FPB addresses
        let mut addr = offset;
        let mut i = 0;
        while i + 4 <= data.len() && addr.is_multiple_of(4) && self.is_debug_reg(addr) {
            let value = u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
            self.write_debug_reg(addr, value);
            addr += 4;
            i += 4;
        }
        if i < data.len() {
            self.sys.write_memory(addr, &data[i..]);
        }
        b"0".to_vec() // Success (probe-rs checks result == 0)
    }

    // -- Debug register routing helpers --

    fn is_debug_reg(&self, addr: u32) -> bool {
        // SCS registers intercepted by BMP server:
        //   0xE000_2000..=0xE000_2FFF: FPB
        //   0xE000_ED00..=0xE000_EDFC: CPUID, VTOR, AIRCR, SCR, CCR, DFSR, CoreDebug, DEMCR
        (0xE000_ED00..=0xE000_EDFC).contains(&addr) || (0xE000_2000..=0xE000_2FFF).contains(&addr)
    }

    fn read_debug_reg(&mut self, addr: u32) -> u32 {
        match addr {
            // VTOR (Vector Table Offset Register): 0xE000_ED08
            0xE000_ED08 => self
                .sys
                .core0
                .scs
                .peek(0xE000_ED08, self.sys.current_tick().0)
                .unwrap_or(0),
            // AIRCR (Application Interrupt and Reset Control): 0xE000_ED0C
            // Return ENDIANNESS=0 (little-endian), VECTKEY placeholder
            0xE000_ED0C => 0xFA05_0000,
            // DFSR (Debug Fault Status Register): 0xE000_ED30
            // Bit 0: HALTED — C_HALT or C_STEP caused the halt
            // Bit 1: BKPT — breakpoint caused the halt
            0xE000_ED30 => {
                if self.dap.running {
                    0
                } else if self.sys.has_breakpoint_at(self.sys.core0.cpu.pc) {
                    0x02 // BKPT
                } else if DebugTarget::is_halted(&self.sys, 0) {
                    0x01 // HALTED (C_HALT or C_STEP)
                } else {
                    0
                }
            }
            core_debug::DHCSR_ADDR => {
                let halted = DebugTarget::is_halted(&self.sys, 0);
                self.sys.core_debug[0].read_dhcsr(halted, false)
            }
            core_debug::DCRDR_ADDR => self.sys.core_debug[0].read_dcrdr(),
            core_debug::DEMCR_ADDR => self.sys.core_debug[0].read_demcr(),
            core_debug::FP_CTRL_ADDR => self.sys.fpb.read_ctrl(),
            a if (core_debug::FP_COMP_BASE..core_debug::FP_COMP_BASE + 32 * 4).contains(&a)
                && (a & 3) == 0 =>
            {
                let idx = ((a - core_debug::FP_COMP_BASE) / 4) as usize;
                self.sys.fpb.read_comp(idx).unwrap_or(0)
            }
            _ => {
                let mut buf = [0u8; 4];
                self.sys.read_memory(addr, &mut buf);
                u32::from_le_bytes(buf)
            }
        }
    }

    fn write_debug_reg(&mut self, addr: u32, value: u32) {
        match addr {
            // VTOR: store via NVIC (which manages the vector table offset)
            0xE000_ED08 => {
                self.sys
                    .core0
                    .scs
                    .write(0xE000_ED08, value, self.sys.current_tick().0);
            }
            // AIRCR: handle system reset request
            0xE000_ED0C => {
                let vectkey = (value >> 16) & 0xFFFF;
                if vectkey == 0x05FA && value & 0x04 != 0 {
                    // SYSRESETREQ: reset the system, preserving memory.
                    // Preserve CoreDebug/FPB state — the debugger's view
                    // of the core survives a system reset.
                    let saved_cd = std::mem::take(&mut self.sys.core_debug);
                    let saved_fpb = std::mem::replace(
                        &mut self.sys.fpb,
                        crate::core_debug::Rp2040FpbUnit::new(),
                    );
                    let vc_corereset = saved_cd[0].read_demcr() & 0x01 != 0;
                    self.sys.reset();
                    self.sys.core_debug = saved_cd;
                    self.sys.fpb = saved_fpb;
                    if vc_corereset {
                        // DEMCR.VC_CORERESET is set — halt at reset vector.
                        // Set C_HALT so probe-rs sees a 1→0 transition when
                        // it later writes C_HALT=0 to resume.
                        self.sys.halt(0);
                        self.sys.core_debug[0].write_dhcsr(0xA05F_0003);
                        self.dap.running = false;
                    } else {
                        // No VC_CORERESET — reset and run (e.g. "reset and run"
                        // from probe-rs reset or IDE reset).
                        // Clear C_HALT so subsequent halt writes produce a
                        // proper 0→1 transition.
                        self.sys.core_debug[0].write_dhcsr(0xA05F_0001); // C_DEBUGEN only
                        self.dap.running = true;
                    }
                }
            }
            a if (0xE000_EDF0..=0xE000_EDFC).contains(&a) => {
                self.handle_core_debug_write(addr, value);
            }
            a if (0xE000_2000..=0xE000_2FFF).contains(&a) => {
                self.handle_fpb_write(addr, value);
            }
            // Other SCS registers (DFSR, SCR, etc.) are accepted but not
            // persisted — they are computed dynamically on read.
            _ => {}
        }
    }

    // -- DAP emulation (mirrors probe_adapter.rs logic) --

    fn dap_read(&mut self, addr: u32) -> u32 {
        // addr bit 0 distinguishes DP (0) vs AP (1) in raw access
        // addr bits 2-3 are the register address
        let is_ap = addr & 1 != 0;
        let reg = ((addr >> 1) & 0x3) as u16 * 4;

        if is_ap {
            self.ap_read((self.dap.select >> 24) & 0xFF, reg)
        } else {
            match reg {
                0x00 => DP_DPIDR,
                0x04 => 0xF000_0000, // CTRL/STAT
                0x08 => self.dap.select,
                _ => 0,
            }
        }
    }

    fn dap_write(&mut self, addr: u32, value: u32) {
        let is_ap = addr & 1 != 0;
        let reg = ((addr >> 1) & 0x3) as u16 * 4;

        if is_ap {
            self.ap_write((self.dap.select >> 24) & 0xFF, reg, value);
        } else if reg == 0x08 {
            self.dap.select = value;
        }
    }

    fn ap_read(&mut self, apsel: u32, addr: u16) -> u32 {
        // Only AP 0 exists (MEM-AP for AHB bus). Other APs return 0.
        if apsel != 0 {
            return 0;
        }
        match addr {
            0x00 => self.dap.csw, // CSW
            0x04 => self.dap.tar, // TAR
            0x0C => {
                // DRW — read from TAR, auto-increment TAR if CSW.AddrInc=Single
                let tar = self.dap.tar;
                let value = if self.is_debug_reg(tar) {
                    self.read_debug_reg(tar)
                } else {
                    let mut buf = [0u8; 4];
                    self.sys.read_memory(tar, &mut buf);
                    u32::from_le_bytes(buf)
                };
                // Auto-increment: CSW bits [5:4] = AddrInc (1=Single)
                if (self.dap.csw >> 4) & 0x3 == 1 {
                    self.dap.tar = self.dap.tar.wrapping_add(4);
                }
                value
            }
            0xF8 => MEM_AP_BASE, // BASE
            0xF4 => MEM_AP_CFG,  // CFG
            0xFC => MEM_AP_IDR,  // IDR
            _ => {
                // CoreDebug / FPB registers accessed via TAR+DRW
                0
            }
        }
    }

    fn ap_write(&mut self, apsel: u32, addr: u16, value: u32) {
        if apsel != 0 {
            return; // Only AP 0 exists
        }
        match addr {
            0x00 => self.dap.csw = value, // CSW
            0x04 => self.dap.tar = value, // TAR
            0x0C => {
                // DRW — write to TAR, auto-increment
                let tar = self.dap.tar;
                if self.is_debug_reg(tar) {
                    self.write_debug_reg(tar, value);
                } else {
                    self.sys.write_memory(tar, &value.to_le_bytes());
                }
                // Auto-increment: CSW bits [5:4] = AddrInc (1=Single)
                if (self.dap.csw >> 4) & 0x3 == 1 {
                    self.dap.tar = self.dap.tar.wrapping_add(4);
                }
            }
            _ => {}
        }
    }

    fn handle_core_debug_write(&mut self, addr: u32, value: u32) {
        match addr {
            core_debug::DHCSR_ADDR => {
                let (halt_changed, step_requested) = self.sys.core_debug[0].write_dhcsr(value);

                if step_requested {
                    // C_STEP=1, C_HALT=0: single-step handles its own
                    // resume internally — don't also process halt_changed.
                    self.sys.single_step(0);
                    self.sys.halt(0);
                    self.dap.running = false;
                    // After step, the core re-enters Debug state. Set C_HALT
                    // in CoreDebug so that the next DHCSR write with C_HALT=0
                    // produces a 1→0 transition that triggers resume.
                    self.sys.core_debug[0].write_dhcsr(0xA05F_0003);
                } else if halt_changed {
                    if value & 0x02 != 0 {
                        // C_HALT set — halt the core
                        self.sys.halt(0);
                        self.dap.running = false;
                    } else {
                        // C_HALT cleared (1→0) — resume execution
                        self.sys.resume(0);
                        self.dap.running = true;
                    }
                }
                // ARMv6-M: "If C_DEBUGEN is cleared to 0 while the PE is
                // in Debug state, the PE exits Debug state."
                if value & 0x01 == 0
                    && (value & 0xFFFF_0000) == 0xA05F_0000
                    && DebugTarget::is_halted(&self.sys, 0)
                {
                    self.sys.resume(0);
                    self.dap.running = true;
                }
            }
            core_debug::DCRSR_ADDR => match self.sys.core_debug[0].write_dcrsr(value) {
                DcrsrAction::ReadReg { reg } => {
                    if let Some(val) = self.sys.read_register(0, reg) {
                        self.sys.core_debug[0].set_dcrdr(val);
                    }
                }
                DcrsrAction::WriteReg { reg, value } => {
                    self.sys.write_register(0, reg, value);
                }
            },
            core_debug::DCRDR_ADDR => self.sys.core_debug[0].write_dcrdr(value),
            core_debug::DEMCR_ADDR => self.sys.core_debug[0].write_demcr(value),
            _ => {}
        }
    }

    fn handle_fpb_write(&mut self, addr: u32, value: u32) {
        match addr {
            core_debug::FP_CTRL_ADDR => self.sys.fpb.write_ctrl(value),
            a if a >= core_debug::FP_COMP_BASE => {
                let idx = ((a - core_debug::FP_COMP_BASE) / 4) as usize;
                self.sys.fpb.write_comp(idx, value);
            }
            _ => {}
        }
    }

    // -- SWD wire-level emulation --

    /// Handle SWD output command: `So<length><value>` or `SO<length><value>`
    ///
    /// Accumulates output bits and tries to parse SWD frames.
    /// SWD frames: [Start=1][APnDP][RnW][A2][A3][Parity][Stop=0][Park=1]
    /// followed by turnaround + ACK (for reads) or turnaround + ACK + DATA + parity (for writes).
    fn handle_swd_out(&mut self, cmd: &[u8]) -> Vec<u8> {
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
        for i in 0..length {
            self.dap.swd_bits.push((value >> i) & 1 != 0);
        }

        // Try to parse SWD request from accumulated bits
        self.try_process_swd_request();

        b"1".to_vec()
    }

    /// Handle SWD input command: `Si<length>` or `SI<length>`
    ///
    /// Returns accumulated response bits from previous SWD processing.
    fn handle_swd_in(&mut self, cmd: &[u8]) -> Vec<u8> {
        let params = &cmd[2..];
        let length = parse_hex_u32(&params[0..2.min(params.len())]).unwrap_or(0) as usize;

        // Collect response bits into a value (LSB first)
        let mut value: u64 = 0;
        for i in 0..length {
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
            if self.dap.swd_bits.len() >= 34 {
                self.dap.swd_bits.remove(0); // turnaround
                let mut value: u32 = 0;
                for i in 0..32 {
                    if self.dap.swd_bits[i] {
                        value |= 1 << i;
                    }
                }
                self.dap.swd_bits.drain(0..32);
                if !self.dap.swd_bits.is_empty() {
                    self.dap.swd_bits.remove(0); // parity
                }

                if ap_ndp {
                    self.ap_write((self.dap.select >> 24) & 0xFF, addr, value);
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
        while self.dap.swd_bits.len() >= 8 {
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
            self.dap.swd_bits.drain(0..8);

            // TARGETSEL write: DP write to addr 0x0C, no ACK
            // Used for SWD multidrop DP selection
            if !rnw && !ap_ndp && addr == 0x0C {
                // No ACK for TARGETSEL. Consume turnaround + 32 data + parity.
                if self.dap.swd_bits.len() >= 34 {
                    self.dap.swd_bits.remove(0); // turnaround
                    let mut targetsel: u32 = 0;
                    for i in 0..32 {
                        if self.dap.swd_bits[i] {
                            targetsel |= 1 << i;
                        }
                    }
                    self.dap.swd_bits.drain(0..32);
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

            if rnw {
                // Read: prepare ACK + DATA + parity
                let value = if ap_ndp {
                    self.ap_read((self.dap.select >> 24) & 0xFF, addr)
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
                for i in 0..32 {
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
                if self.dap.swd_bits.len() >= 34 {
                    // turnaround + 32 data + parity already buffered
                    self.dap.swd_bits.remove(0); // turnaround
                    let mut value: u32 = 0;
                    for i in 0..32 {
                        if self.dap.swd_bits[i] {
                            value |= 1 << i;
                        }
                    }
                    self.dap.swd_bits.drain(0..32);
                    if !self.dap.swd_bits.is_empty() {
                        self.dap.swd_bits.remove(0); // parity
                    }

                    if ap_ndp {
                        self.ap_write((self.dap.select >> 24) & 0xFF, addr, value);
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

    fn dp_read(&self, addr: u16) -> u32 {
        // DP address encoding: upper nibble = bank, lower nibble = register offset
        // probe-rs sends TARGETID as 0x24 (bank 2, offset 0x04)
        // SWD wire-level uses SELECT.DPBANKSEL + header A2:A3
        let (bank, offset) = if addr > 0x0C {
            // Encoded address from ADIv5 high-level commands
            ((addr >> 4) as u32, addr & 0x0F)
        } else {
            // Raw offset from SWD wire-level (use SELECT.DPBANKSEL)
            ((self.dap.select & 0xF), addr)
        };

        match offset {
            // DPIDR (0x00): readable from any bank
            0x00 => DP_DPIDR,
            // CTRL/STAT (0x04): bank-sensitive
            0x04 => match bank {
                0 => 0xF000_0000, // CTRL/STAT: powered up
                2 => DP_TARGETID,
                3 => {
                    // DLPIDR: instance ID from TARGETSEL[31:28], protocol version 1
                    let instance = (self.dap.current_targetsel >> 28) & 0xF;
                    (instance << 28) | 0x0000_0001
                }
                _ => 0,
            },
            // SELECT (0x08): not banked
            0x08 => self.dap.select,
            // RDBUFF (0x0C): not banked
            0x0C => 0,
            _ => 0,
        }
    }

    fn dp_write(&mut self, addr: u16, value: u32) {
        match addr {
            0x04 => {} // CTRL/STAT write — ignore (power-up request etc.)
            0x08 => self.dap.select = value,
            // TARGETSEL (0x0C): update current DP for multidrop
            // (actual access routing remains core0 — multidrop is accepted
            // but not fully routed, which is correct for single-core targets)
            0x0C => self.dap.current_targetsel = value,
            _ => {}
        }
    }
}

// -- Hex parsing helpers --

fn parse_hex_u32(hex: &[u8]) -> Option<u32> {
    let s = std::str::from_utf8(hex).ok()?;
    u32::from_str_radix(s, 16).ok()
}

fn parse_hex_u64(hex: &[u8]) -> Option<u64> {
    let s = std::str::from_utf8(hex).ok()?;
    u64::from_str_radix(s, 16).ok()
}

fn parse_hex_u8(hex: &[u8]) -> Option<u8> {
    let s = std::str::from_utf8(hex).ok()?;
    u8::from_str_radix(s, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Helper: create a BmpServer with in-memory buffers.
    fn make_server(input: &[u8]) -> BmpServer<Cursor<Vec<u8>>, Vec<u8>> {
        let sys = Rp2040System::new();
        BmpServer {
            sys,
            reader: BufReader::new(Cursor::new(input.to_vec())),
            writer: BufWriter::new(Vec::new()),
            dap: DapState::default(),
        }
    }

    #[test]
    fn handshake() {
        let mut server = make_server(b"");
        let resp = server.handle_command(b"GA");
        assert!(resp.starts_with(b"essiun"));
    }

    #[test]
    fn high_level_check() {
        let mut server = make_server(b"");
        let resp = server.handle_command(b"HC");
        assert_eq!(resp, b"3"); // Protocol V3 (ADIv5 always available)
    }

    #[test]
    fn dp_read_dpidr() {
        let mut server = make_server(b"");
        // Hd00ff0000 — index=00, ff, addr=0000 (DPIDR)
        let resp = server.handle_command(b"Hd00ff0000");
        assert_eq!(
            std::str::from_utf8(&resp).unwrap(),
            format!("{:08x}", DP_DPIDR)
        );
    }

    #[test]
    fn ap_read_idr() {
        let mut server = make_server(b"");
        // Ha0000<addr> — V0P style: apsel=00, addr=01FC (IDR at 0xFC with 0x100 flag)
        let resp = server.handle_command(b"Ha0001fc");
        assert_eq!(
            std::str::from_utf8(&resp).unwrap(),
            format!("{:08x}", MEM_AP_IDR)
        );
    }

    #[test]
    fn memory_read_write() {
        let mut server = make_server(b"");

        // Write 4 bytes to SRAM
        // Hm + index(2) + apsel(2) + csw(8) + align(2) + offset(8) + count(8) + hex_data
        //      00         00         23000052   02         20000000     00000004   deadbeef
        let write_cmd = b"Hm000023000052022000000000000004deadbeef";
        let resp = server.handle_command(write_cmd);
        assert_eq!(resp, b"0"); // 0 = success

        // Read back 4 bytes
        // HM + index(2) + apsel(2) + csw(8) + offset(8) + count(8)
        //      00         00         23000052   20000000     00000004
        let read_cmd = b"HM0000230000522000000000000004";
        let resp = server.handle_command(read_cmd);
        assert_eq!(std::str::from_utf8(&resp).unwrap(), "deadbeef");
    }

    #[test]
    fn get_voltage() {
        let mut server = make_server(b"");
        let resp = server.handle_command(b"GV");
        assert_eq!(resp, b"3300");
    }
}
