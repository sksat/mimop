//! RTT E2E tests.
//!
//! Runs real rtt-target firmware on the emulator, then reads RTT output
//! using the core/src/rtt.rs parser.
//!
//! The firmware is built in a separate workspace (tests/firmware-rtt/)
//! to avoid critical-section feature flag conflicts with the main workspace.
//! Build it with: cd tests/firmware-rtt && cargo build --release

use essiun_core::debug::DebugTarget;
use essiun_core::rtt;
use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;

/// Build and load RTT test firmware ELF by binary name.
/// Always rebuilds to avoid stale artifacts when firmware sources change.
/// Returns None if the ARM toolchain (thumbv6m-none-eabi) is unavailable.
fn load_rtt_firmware(name: &str) -> Option<Vec<u8>> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fw_dir = manifest_dir.join("tests/firmware-rtt");
    let elf_path = fw_dir.join("target/thumbv6m-none-eabi/release").join(name);
    let status = std::process::Command::new("cargo")
        .args(["build", "--release", "--bin", name])
        .current_dir(&fw_dir)
        .status()
        .ok()?;
    if !status.success() || !elf_path.exists() {
        return None;
    }
    std::fs::read(&elf_path).ok()
}

/// Helper: run firmware and read RTT up channel 0 output.
fn run_and_read_rtt(elf_data: &[u8], ticks: u64) -> (Rp2040System, String) {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf_data).expect("failed to load ELF");
    sys.run_until(Tick(ticks));

    let sram_base = 0x20000000u32;
    let sram_size = 264 * 1024;
    let mut sram = vec![0u8; sram_size];
    sys.read_memory(sram_base, &mut sram);

    let cb_offset = rtt::scan_for_rtt(&sram).expect("RTT control block not found");
    let header = rtt::RttHeader::parse(&sram[cb_offset..]).expect("RTT header parse failed");
    let cb_size = header.control_block_size();
    let channels = rtt::parse_up_channels(&sram[cb_offset..cb_offset + cb_size])
        .expect("channel parse failed");
    let ch = &channels[0];

    let buf_offset = (ch.buffer_ptr - sram_base) as usize;
    let ring_buf = &sram[buf_offset..buf_offset + ch.buffer_size as usize];

    let mut out = vec![0u8; ch.buffer_size as usize];
    let (n, _) = ch.read_from_buffer(ring_buf, &mut out);
    let output = String::from_utf8_lossy(&out[..n]).into_owned();

    (sys, output)
}

/// Skip macro for firmware unavailability.
macro_rules! require_rtt_fw {
    ($name:expr) => {
        match load_rtt_firmware($name) {
            Some(data) => data,
            None => {
                eprintln!(
                    "skipping: {} firmware not available (build with: cd tests/firmware-rtt && cargo build --release)",
                    $name
                );
                return;
            }
        }
    };
}

/// Single message: "Hello RTT!\n"
#[test]
fn rtt_hello_single_message() {
    let elf_data = require_rtt_fw!("rtt_hello");
    let (_sys, output) = run_and_read_rtt(&elf_data, 500_000);
    eprintln!("RTT output: {:?}", output);
    assert!(
        output.contains("Hello RTT!"),
        "expected 'Hello RTT!' in: {:?}",
        output
    );
}

/// Streaming: 10 sequential messages "msg 0" through "msg 9"
#[test]
fn rtt_stream_multiple_messages() {
    let elf_data = require_rtt_fw!("rtt_stream");
    let (_sys, output) = run_and_read_rtt(&elf_data, 1_000_000);
    eprintln!("RTT output ({} bytes): {:?}", output.len(), output);

    // All 10 messages should be present
    for i in 0..10 {
        let expected = format!("msg {}", i);
        assert!(
            output.contains(&expected),
            "missing '{}' in RTT output: {:?}",
            expected,
            output
        );
    }
}

/// Overflow: writes ~2KB into a 1024-byte buffer.
/// rtt-target uses NoBlockSkip mode by default — messages that don't fit
/// are silently dropped. We verify that at least some messages are readable
/// and the ring buffer is not corrupted.
#[test]
fn rtt_overflow_does_not_corrupt() {
    let elf_data = require_rtt_fw!("rtt_overflow");
    let (_sys, output) = run_and_read_rtt(&elf_data, 2_000_000);
    eprintln!("RTT overflow output ({} bytes): {:?}", output.len(), output);

    // Should have some data (buffer isn't empty)
    assert!(
        !output.is_empty(),
        "expected some RTT output after overflow"
    );

    // Should contain valid line format (not corrupted binary data)
    // At least one "overflow line NNN" should be readable
    assert!(
        output.contains("overflow line"),
        "expected at least one 'overflow line' in output: {:?}",
        output
    );

    // Buffer should not exceed its size (no read past boundary)
    assert!(
        output.len() <= 1024,
        "output ({} bytes) should not exceed buffer size (1024)",
        output.len()
    );
}

// ---------------------------------------------------------------------------
// defmt over RTT tests (firmware-defmt/ separate workspace)
// ---------------------------------------------------------------------------

/// Load pre-built defmt test firmware ELF by binary name.
fn load_defmt_firmware(name: &str) -> Option<Vec<u8>> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fw_dir = manifest_dir.join("tests/firmware-defmt");
    let elf_path = fw_dir.join("target/thumbv6m-none-eabi/release").join(name);
    let status = std::process::Command::new("cargo")
        .args(["build", "--release", "--bin", name])
        .current_dir(&fw_dir)
        .status()
        .ok()?;
    if !status.success() || !elf_path.exists() {
        return None;
    }
    std::fs::read(&elf_path).ok()
}

macro_rules! require_defmt_fw {
    ($name:expr) => {
        match load_defmt_firmware($name) {
            Some(data) => data,
            None => {
                eprintln!("skipping {}: firmware-defmt build unavailable", $name);
                return;
            }
        }
    };
}

/// Find _SEGGER_RTT symbol address from ELF.
fn find_rtt_symbol(elf_data: &[u8]) -> Option<u32> {
    use object::{Object, ObjectSymbol};
    let file = object::File::parse(elf_data).ok()?;
    for sym in file.symbols() {
        if let Ok("_SEGGER_RTT") = sym.name() {
            return Some(sym.address() as u32);
        }
    }
    None
}

/// defmt over RTT: verify that the RTT control block contains defmt data.
#[test]
fn defmt_rtt_raw_data() {
    let elf_data = require_defmt_fw!("defmt_hello");
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf_data).unwrap();
    sys.run_until(Tick(1_000_000));

    // Find RTT control block via ELF symbol (SRAM scan may false-positive on .text)
    let cb_addr = find_rtt_symbol(&elf_data).expect("_SEGGER_RTT symbol not found");
    eprintln!("RTT control block at {:#010x}", cb_addr);

    // Read control block directly from emulator memory
    let mut cb_buf = [0u8; 48]; // header (24) + 1 channel (24)
    let n = sys.read_memory(cb_addr, &mut cb_buf);
    assert_eq!(n, 48, "failed to read RTT control block");

    let header = rtt::RttHeader::parse(&cb_buf).expect("RTT header parse failed");
    eprintln!("Header: {:?}", header);

    let channels = rtt::parse_up_channels(&cb_buf).expect("channel parse failed");
    eprintln!("Up channels: {}", channels.len());

    assert!(!channels.is_empty(), "expected at least 1 up channel");
    let ch = &channels[0];
    eprintln!(
        "Ch0: buffer_ptr={:#010x} size={} write={} read={} flags={}",
        ch.buffer_ptr, ch.buffer_size, ch.write_offset, ch.read_offset, ch.flags
    );

    assert!(ch.buffer_size > 0, "buffer_size should be > 0");
    assert!(
        ch.write_offset > 0,
        "write_offset should be > 0 (defmt should have written something)"
    );

    // Read the raw ring buffer data from emulator memory
    let mut ring_buf = vec![0u8; ch.buffer_size as usize];
    sys.read_memory(ch.buffer_ptr, &mut ring_buf);
    let mut out = vec![0u8; ch.buffer_size as usize];
    let (n, _) = ch.read_from_buffer(&ring_buf, &mut out);
    eprintln!("Raw RTT data ({} bytes): {:02x?}", n, &out[..n]);

    assert!(n > 0, "expected non-empty defmt data in RTT buffer");
}
