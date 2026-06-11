//! Debugger E2E tests (GDB RSP server + real GDB/LLDB clients).
//!
//! Two layers:
//! 1. Mock connection tests — in-process, no TCP, no external tools.
//!    Pre-load RSP commands into a buffer, run `GdbStub::run_blocking`,
//!    verify responses and target state.
//! 2. Real debugger tests — spawn essiun CLI as GDB server, connect with
//!    arm-none-eabi-gdb or lldb. Skip gracefully if toolchain absent.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use essiun_core::debug::DebugTarget;
use essiun_rp2040::debugger::GdbTarget;
use essiun_rp2040::system::Rp2040System;
use gdbstub::common::Signal;
use gdbstub::conn::{Connection, ConnectionExt};
use gdbstub::stub::{GdbStub, MultiThreadStopReason, run_blocking};
use gdbstub::target::Target;

// ---------------------------------------------------------------------------
// Mock Connection
// ---------------------------------------------------------------------------

/// Shared state between the connection and test harness.
struct MockState {
    /// Bytes to feed to gdbstub (from "GDB client").
    input: VecDeque<u8>,
    /// Bytes written by gdbstub (to "GDB client").
    output: Vec<u8>,
}

/// In-memory GDB connection for testing.
#[derive(Clone)]
struct MockConn {
    state: Rc<RefCell<MockState>>,
}

impl MockConn {
    fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(MockState {
                input: VecDeque::new(),
                output: Vec::new(),
            })),
        }
    }

    /// Queue a raw RSP packet (adds framing: +$..#checksum).
    /// The leading + is the ACK for the previous server response.
    fn send_packet(&self, payload: &str) {
        let checksum: u8 = payload.bytes().fold(0u8, |acc, b| acc.wrapping_add(b));
        let packet = format!("+${}#{:02x}", payload, checksum);
        self.state.borrow_mut().input.extend(packet.bytes());
    }

    /// Extract response payloads from output (strips $, #xx, and + acks).
    fn responses(&self) -> Vec<String> {
        let s = self.state.borrow();
        let raw = String::from_utf8_lossy(&s.output);
        let mut responses = Vec::new();
        let mut i = 0;
        let bytes = raw.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'+' {
                i += 1;
                continue;
            }
            if bytes[i] == b'$' {
                if let Some(hash_pos) = raw[i..].find('#') {
                    let payload = &raw[i + 1..i + hash_pos];
                    responses.push(payload.to_string());
                    i += hash_pos + 3; // skip #xx
                } else {
                    break;
                }
            } else {
                i += 1;
            }
        }
        responses
    }
}

impl Connection for MockConn {
    type Error = std::io::Error;

    fn write(&mut self, byte: u8) -> Result<(), Self::Error> {
        self.state.borrow_mut().output.push(byte);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl ConnectionExt for MockConn {
    fn read(&mut self) -> Result<u8, Self::Error> {
        self.state
            .borrow_mut()
            .input
            .pop_front()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "no more input"))
    }

    fn peek(&mut self) -> Result<Option<u8>, Self::Error> {
        Ok(self.state.borrow().input.front().copied())
    }
}

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

fn load_instructions(sys: &mut Rp2040System, pc: u32, instructions: &[u16]) {
    for (i, &hw) in instructions.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &hw.to_le_bytes());
    }
    sys.core0.cpu.pc = pc;
    sys.core0.cpu.sp_main = 0x20042000;
    sys.set_boot_params(pc, 0x20042000, 0);
}

/// Run a GDB session with pre-loaded commands.
/// Returns (responses, target) after the session ends.
fn run_gdb_session(mut target: GdbTarget, conn: MockConn) -> (Vec<String>, GdbTarget) {
    let gdb = GdbStub::new(conn.clone());

    enum TestEventLoop {}
    impl run_blocking::BlockingEventLoop for TestEventLoop {
        type Target = GdbTarget;
        type Connection = MockConn;
        type StopReason = MultiThreadStopReason<u32>;

        fn wait_for_stop_reason(
            target: &mut GdbTarget,
            conn: &mut Self::Connection,
        ) -> Result<
            run_blocking::Event<Self::StopReason>,
            run_blocking::WaitForStopReasonError<
                <Self::Target as Target>::Error,
                <Self::Connection as Connection>::Error,
            >,
        > {
            use essiun_rp2040::debugger::RunEvent;
            let poll_incoming = || conn.peek().map(|b| b.is_some()).unwrap_or(true);
            match target.run_until_event(poll_incoming) {
                RunEvent::Stop(reason) => Ok(run_blocking::Event::TargetStopped(reason)),
                RunEvent::IncomingData => {
                    let byte = conn
                        .read()
                        .map_err(run_blocking::WaitForStopReasonError::Connection)?;
                    Ok(run_blocking::Event::IncomingData(byte))
                }
            }
        }

        fn on_interrupt(
            _target: &mut GdbTarget,
        ) -> Result<Option<MultiThreadStopReason<u32>>, <GdbTarget as Target>::Error> {
            Ok(Some(MultiThreadStopReason::Signal(Signal::SIGINT)))
        }
    }

    // run_blocking will eventually fail with connection EOF when input depletes
    let _ = gdb.run_blocking::<TestEventLoop>(&mut target);
    let responses = conn.responses();
    (responses, target)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn gdb_qsupported_responds() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    let (responses, _) = run_gdb_session(target, conn);

    assert!(
        !responses.is_empty(),
        "should receive response to qSupported"
    );
    assert!(
        responses[0].contains("PacketSize="),
        "qSupported response should include PacketSize, got: {}",
        responses[0]
    );
}

#[test]
fn gdb_read_registers() {
    let mut sys = Rp2040System::new();
    sys.core0.cpu.r[0] = 0x42;
    sys.core0.cpu.pc = 0x20000100;
    sys.core0.cpu.sp_main = 0x20042000;

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("Hg1"); // set thread for register ops
    conn.send_packet("g"); // read all registers

    let (responses, _) = run_gdb_session(target, conn);

    // gdbstub uses RLE encoding in responses, so we can't easily parse the
    // register hex directly. Instead verify that a non-trivial response was
    // sent (not empty, not an error).
    // The 3rd response should be the register data (after qSupported + Hg OK).
    assert!(
        responses.len() >= 3,
        "should have at least 3 responses (qSupported, Hg, registers)"
    );
    let reg_response = &responses[2];
    // Should not be an error packet
    assert!(
        !reg_response.starts_with('E'),
        "register read should not return error: {}",
        reg_response
    );
    // Should contain hex data (possibly with RLE encoding *)
    assert!(
        reg_response.len() > 20,
        "register response should be substantial: {}",
        reg_response
    );
    // Verify the first 8 chars decode to r0=0x42 (even with RLE, the first
    // register is unlikely to be RLE-compressed since it's non-zero)
    assert!(
        reg_response.starts_with("42000000") || reg_response.starts_with("420*"), // RLE: '0' repeated
        "r0 should start with 42, got: {}",
        &reg_response[..16.min(reg_response.len())]
    );
}

#[test]
fn gdb_read_memory() {
    let mut sys = Rp2040System::new();
    sys.bus
        .sram_mut()
        .load(0x20000000, &[0xDE, 0xAD, 0xBE, 0xEF]);

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("m20000000,4");

    let (responses, _) = run_gdb_session(target, conn);

    let mem_response = responses
        .iter()
        .find(|r| r == &"deadbeef")
        .expect("should have memory data response");
    assert_eq!(mem_response, "deadbeef");
}

#[test]
fn gdb_write_memory_and_verify() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("M20000000,4:deadbeef");
    conn.send_packet("m20000000,4"); // read back

    let (responses, _) = run_gdb_session(target, conn);

    // Should have OK for write and data for read
    assert!(
        responses.iter().any(|r| r == "OK"),
        "memory write should return OK"
    );
    assert!(
        responses.iter().any(|r| r == "deadbeef"),
        "read-back should return written data"
    );
}

#[test]
fn gdb_read_mmio_peripheral() {
    let mut sys = Rp2040System::new();
    // Enable UART0 by writing to CR register (offset 0x030)
    sys.periph.uart0.write(0x030, 0x0301); // TXE | RXE | UARTEN

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("m40034030,4"); // Read UART0 CR at 0x40034000 + 0x030

    let (responses, _) = run_gdb_session(target, conn);

    // UART0 CR should have the written value (0x0301).
    // The response may use GDB run-length encoding, so check prefix.
    let has_mmio_data = responses.iter().any(|r| r.starts_with("0103"));
    assert!(
        has_mmio_data,
        "should read UART0 CR register via MMIO (0x0301 → starts with '0103'): {:?}",
        responses
    );
}

#[test]
fn gdb_set_breakpoint() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("Z0,20000100,2"); // software breakpoint

    let (responses, _) = run_gdb_session(target, conn);

    assert!(
        responses.iter().any(|r| r == "OK"),
        "breakpoint set should return OK"
    );
}

#[test]
fn gdb_thread_listing_single_core() {
    let sys = Rp2040System::new();
    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("qfThreadInfo");

    let (responses, _) = run_gdb_session(target, conn);

    let thread_response = responses
        .iter()
        .find(|r| r.starts_with('m'))
        .expect("should have thread info starting with 'm'");
    // Should contain thread 1 (core 0). Core 1 is not running.
    assert!(
        thread_response.contains('1'),
        "should list thread 1 (core 0): {}",
        thread_response
    );
}

#[test]
fn gdb_single_step_advances_pc() {
    let mut sys = Rp2040System::new();
    // MOVS R0, #42; MOVS R1, #7; B .-2
    load_instructions(&mut sys, 0x20000000, &[0x202A, 0x2107, 0xE7FE]);

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    // Single step: use 's' (step) command directly
    conn.send_packet("s");

    let (responses, target) = run_gdb_session(target, conn);

    // After single step, the instruction at PC=0x20000000 (MOVS R0, #42)
    // should have been executed.
    assert_eq!(target.sys.read_register(0, 0), Some(42), "R0 = 42");
    assert_eq!(
        target.sys.read_register(0, 15),
        Some(0x20000002),
        "PC advanced"
    );

    // Stop reply should include SIGTRAP (S05)
    assert!(
        responses.iter().any(|r| r == "S05"),
        "should send SIGTRAP stop reply: {:?}",
        responses
    );
}

#[test]
fn gdb_continue_to_breakpoint() {
    let mut sys = Rp2040System::new();
    // MOVS R0, #1; MOVS R1, #2; MOVS R2, #3; B .-2
    load_instructions(&mut sys, 0x20000000, &[0x2001, 0x2102, 0x2203, 0xE7FE]);

    let target = GdbTarget::new(sys);
    let conn = MockConn::new();

    conn.send_packet("qSupported:multiprocess+");
    conn.send_packet("Z0,20000004,2"); // breakpoint at third instruction
    conn.send_packet("Hc1");
    conn.send_packet("vCont;c"); // continue
    // After breakpoint hit, read registers
    conn.send_packet("g");

    let (responses, target) = run_gdb_session(target, conn);

    // Should have stopped at breakpoint — R0=1, R1=2, R2 still 0
    assert_eq!(target.sys.read_register(0, 0), Some(1), "R0 = 1");
    assert_eq!(target.sys.read_register(0, 1), Some(2), "R1 = 2");
    assert_eq!(
        target.sys.read_register(0, 2),
        Some(0),
        "R2 = 0 (not yet executed)"
    );
    assert_eq!(
        target.sys.read_register(0, 15),
        Some(0x20000004),
        "PC at breakpoint"
    );

    // Check that a stop reply was sent (contains "T05" for SIGTRAP)
    assert!(
        responses.iter().any(|r| r.starts_with("T05")),
        "should have SIGTRAP stop reply: {:?}",
        responses
    );
}

// ===========================================================================
// Integration tests using real debuggers (skip if toolchain absent)
// ===========================================================================

mod real_debugger {
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};

    /// Check if a tool is available on PATH.
    fn has_tool(name: &str) -> bool {
        Command::new(name).arg("--version").output().is_ok()
    }

    /// Build the store42 firmware ELF. Returns the path to the ELF file.
    /// Uses OnceLock to avoid parallel builds racing on the same files.
    fn build_store42_elf() -> Option<PathBuf> {
        use std::sync::OnceLock;
        static ELF_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

        ELF_PATH
            .get_or_init(|| {
                if !has_tool("arm-none-eabi-as") {
                    return None;
                }
                let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/firmware");
                let src = dir.join("store42.s");
                let obj = dir.join("store42.o");
                let elf = dir.join("store42.elf");
                let ld = dir.join("minimal.ld");

                let ok = Command::new("arm-none-eabi-as")
                    .args(["-mcpu=cortex-m0plus", "-mthumb"])
                    .arg(&src)
                    .arg("-o")
                    .arg(&obj)
                    .status()
                    .ok()
                    .is_some_and(|s| s.success());
                if !ok {
                    return None;
                }

                let ok = Command::new("arm-none-eabi-ld")
                    .arg("-T")
                    .arg(&ld)
                    .arg(&obj)
                    .arg("-o")
                    .arg(&elf)
                    .status()
                    .ok()
                    .is_some_and(|s| s.success());
                if ok { Some(elf) } else { None }
            })
            .clone()
    }

    /// Find a free TCP port.
    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    /// Locate the essiun CLI binary from the Cargo target directory.
    /// Does NOT invoke cargo build (would deadlock under cargo test).
    /// The binary must be built before running tests (cargo build -p essiun-cli).
    fn essiun_bin() -> Option<PathBuf> {
        // Try CARGO_TARGET_DIR, then default workspace target/debug/
        let target_dir = std::env::var("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                p.pop(); // up from rp2040/ to workspace root
                p.join("target")
            });
        let bin = target_dir.join("debug/essiun");
        if bin.exists() {
            Some(bin)
        } else {
            eprintln!(
                "essiun CLI binary not found at {:?}. Run: cargo build -p essiun-cli",
                bin
            );
            None
        }
    }

    /// Start the essiun GDB server as a subprocess.
    /// Waits until the TCP port is accepting connections.
    fn start_gdb_server(elf: &Path, port: u16) -> Option<Child> {
        let bin = essiun_bin()?;

        let child = Command::new(&bin)
            .args(["run", &elf.to_string_lossy(), "--gdb", &port.to_string()])
            .stderr(Stdio::inherit()) // Let stderr flow to test output
            .stdout(Stdio::null())
            .spawn()
            .ok()?;

        // Poll until the server has bound the port (without consuming
        // the accept — the server only accepts one connection).
        for _ in 0..50 {
            if TcpListener::bind(format!("127.0.0.1:{}", port)).is_err() {
                // Port is taken by the server — it's ready for GDB
                return Some(child);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        None
    }

    /// Find a working ARM GDB binary (arm-none-eabi-gdb or gdb-multiarch).
    fn find_arm_gdb() -> Option<&'static str> {
        ["arm-none-eabi-gdb", "gdb-multiarch"]
            .into_iter()
            .find(|name| has_tool(name))
    }

    /// Run ARM GDB in batch mode with the given commands.
    /// Returns combined stdout + stderr (GDB prints to both).
    fn run_gdb(elf: &Path, port: u16, commands: &[&str]) -> Option<String> {
        let gdb = find_arm_gdb()?;

        let mut args = vec![
            "-batch".to_string(),
            "-nx".to_string(),
            "-ex".to_string(),
            "set pagination off".to_string(),
            "-ex".to_string(),
            format!("target remote :{}", port),
        ];
        for cmd in commands {
            args.push("-ex".to_string());
            args.push(cmd.to_string());
        }
        args.push("-ex".to_string());
        args.push("disconnect".to_string());
        args.push(elf.to_string_lossy().to_string());

        let output = Command::new(gdb).args(&args).output().ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        Some(format!("{}{}", stdout, stderr))
    }

    #[test]
    fn real_gdb_connect_and_read_registers() {
        if find_arm_gdb().is_none() || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_gdb(&elf, port, &["info registers"]).unwrap_or_default();
        server.kill().ok();
        server.wait().ok();

        // Verify registers are present in output
        assert!(
            output.contains("r0"),
            "output should contain r0:\n{}",
            output
        );
        assert!(
            output.contains("sp"),
            "output should contain sp:\n{}",
            output
        );
        assert!(
            output.contains("pc"),
            "output should contain pc:\n{}",
            output
        );
        assert!(
            output.contains("xpsr"),
            "output should contain xpsr:\n{}",
            output
        );
        assert!(
            output.contains("0x20000008"),
            "PC should be at reset_handler"
        );
    }

    #[test]
    fn real_gdb_single_step_and_breakpoint() {
        if find_arm_gdb().is_none() || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_gdb(
            &elf,
            port,
            &[
                "stepi",                   // execute MOVS R0, #42
                "info registers r0 pc",    // verify R0=42
                "break *0x2000000e",       // breakpoint at 'b .' (infinite loop)
                "continue",                // run to breakpoint
                "info registers r0 r1 pc", // verify R0=42, R1=0x20010000
            ],
        )
        .unwrap_or_default();

        server.kill().ok();
        server.wait().ok();

        // After stepi: R0 should be 42
        assert!(
            output.contains("0x2a"),
            "R0 should be 42 (0x2a) after stepi:\n{}",
            output
        );
        // After continue to breakpoint: R1 should be 0x20010000
        assert!(
            output.contains("0x20010000"),
            "R1 should be 0x20010000 after continue:\n{}",
            output
        );
    }

    #[test]
    fn real_gdb_memory_read() {
        if find_arm_gdb().is_none() || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_gdb(
            &elf,
            port,
            &[
                // Run past the STR instruction to write 42 to 0x20010000
                "break *0x2000000e", // b . (infinite loop)
                "continue",
                "x/1xw 0x20010000", // read the stored value
            ],
        )
        .unwrap_or_default();

        server.kill().ok();
        server.wait().ok();

        // Memory at 0x20010000 should contain 42 (0x2a)
        assert!(
            output.contains("0x0000002a"),
            "memory should contain 42 (0x0000002a):\n{}",
            output
        );
    }

    // -----------------------------------------------------------------------
    // Target description tests
    // -----------------------------------------------------------------------

    #[test]
    fn real_gdb_target_description() {
        if find_arm_gdb().is_none() || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_gdb(
            &elf,
            port,
            &[
                "show architecture",
                // Verify GDB recognized the ARM M-profile target from XML
                "info registers xpsr msp psp primask control",
                // Verify Thumb disassembly (not ARM A-profile)
                "disassemble /r 0x20000008,+4",
            ],
        )
        .unwrap_or_default();

        server.kill().ok();
        server.wait().ok();

        // GDB should detect ARM M-profile from XML target description.
        // GDB reports "armv3m" (from org.gnu.gdb.arm.m-profile feature) but
        // correctly uses Thumb disassembly regardless.
        assert!(
            output.contains("arm"),
            "GDB should detect ARM architecture:\n{}",
            output
        );
        // Thumb disassembly: should show "movs r0, #42" not ARM A-profile
        assert!(
            output.contains("movs") && output.contains("#42"),
            "disassembly should be Thumb (movs r0, #42):\n{}",
            output
        );
        // m-system registers should be accessible
        assert!(
            output.contains("xpsr"),
            "xpsr register should be accessible:\n{}",
            output
        );
        assert!(
            output.contains("msp"),
            "msp register should be accessible:\n{}",
            output
        );
        assert!(
            output.contains("primask"),
            "primask register should be accessible:\n{}",
            output
        );
        assert!(
            output.contains("control"),
            "control register should be accessible:\n{}",
            output
        );
    }

    // -----------------------------------------------------------------------
    // LLDB integration tests
    // -----------------------------------------------------------------------

    /// Run lldb in batch mode with the given commands.
    /// Returns combined stdout + stderr.
    fn run_lldb(port: u16, commands: &[&str]) -> Option<String> {
        let mut args = vec![
            "-b".to_string(), // batch mode
            "-o".to_string(),
            format!("gdb-remote {}", port),
        ];
        for cmd in commands {
            args.push("-o".to_string());
            args.push(cmd.to_string());
        }
        args.push("-o".to_string());
        args.push("process detach".to_string());

        let mut child = Command::new("lldb")
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;

        // Timeout to prevent CI hangs if breakpoint/continue doesn't return
        let timeout = std::time::Duration::from_secs(10);
        let start = std::time::Instant::now();
        loop {
            if let Some(_status) = child.try_wait().ok().flatten() {
                break;
            }
            if start.elapsed() > timeout {
                eprintln!("lldb timed out after {:?}", timeout);
                child.kill().ok();
                child.wait().ok();
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        let output = child.wait_with_output().ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        Some(format!("{}{}", stdout, stderr))
    }

    #[test]
    fn real_lldb_connect_and_read_registers() {
        if !has_tool("lldb") || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: lldb or arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_lldb(port, &["register read"]).unwrap_or_default();
        server.kill().ok();
        server.wait().ok();

        // Verify key registers are present
        assert!(output.contains("r0"), "should contain r0:\n{}", output);
        assert!(output.contains("sp"), "should contain sp:\n{}", output);
        assert!(output.contains("pc"), "should contain pc:\n{}", output);
        assert!(output.contains("xpsr"), "should contain xpsr:\n{}", output);
        assert!(
            output.contains("0x20000008"),
            "PC should be at reset_handler:\n{}",
            output
        );
        // Verify Thumb disassembly (not ARM A-profile) via qProcessInfo triple
        assert!(
            output.contains("movs") || output.contains("mov"),
            "LLDB should show Thumb disassembly (movs/mov), not ARM:\n{}",
            output
        );
    }

    #[test]
    fn real_lldb_single_step() {
        if !has_tool("lldb") || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: lldb or arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_lldb(
            port,
            &[
                "thread step-inst",    // execute MOVS R0, #42
                "register read r0 pc", // verify
            ],
        )
        .unwrap_or_default();

        server.kill().ok();
        server.wait().ok();

        // R0 should be 42 (0x2a) after step
        assert!(
            output.contains("0x0000002a"),
            "R0 should be 42 (0x2a) after step:\n{}",
            output
        );
    }

    #[test]
    fn real_lldb_breakpoint_and_continue() {
        if !has_tool("lldb") || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: lldb or arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_lldb(
            port,
            &[
                "breakpoint set --address 0x2000000e", // breakpoint at 'b .' (infinite loop)
                "continue",                            // run to breakpoint
                "register read r0 r1 pc",              // verify registers
            ],
        )
        .unwrap_or_default();

        server.kill().ok();
        server.wait().ok();

        eprintln!("LLDB breakpoint output:\n{}", output);

        // R0 should be 42 (0x2a)
        assert!(
            output.contains("0x0000002a"),
            "R0 should be 42 (0x2a) after continue to breakpoint:\n{}",
            output
        );
        // R1 should be 0x20010000 (store address)
        assert!(
            output.contains("0x20010000"),
            "R1 should be 0x20010000 after continue to breakpoint:\n{}",
            output
        );
    }

    #[test]
    fn real_lldb_target_description_registers() {
        if !has_tool("lldb") || !has_tool("arm-none-eabi-as") {
            eprintln!("skipping: lldb or arm-none-eabi toolchain not available");
            return;
        }
        let elf = match build_store42_elf() {
            Some(e) => e,
            None => {
                eprintln!("skipping: firmware build failed");
                return;
            }
        };

        let port = free_port();
        let mut server = match start_gdb_server(&elf, port) {
            Some(s) => s,
            None => {
                eprintln!("skipping: could not start GDB server");
                return;
            }
        };

        let output = run_lldb(
            port,
            &[
                // Verify LLDB received all m-profile + m-system registers
                "register read xpsr msp psp primask control",
            ],
        )
        .unwrap_or_default();

        server.kill().ok();
        server.wait().ok();

        // m-system registers should be accessible via XML target description
        assert!(
            output.contains("xpsr"),
            "xpsr should be accessible:\n{}",
            output
        );
        assert!(
            output.contains("msp"),
            "msp should be accessible:\n{}",
            output
        );
        assert!(
            output.contains("primask"),
            "primask should be accessible:\n{}",
            output
        );
        assert!(
            output.contains("control"),
            "control should be accessible:\n{}",
            output
        );
    }
}
