//! Phase S-5 (b): AVR firmware integration tests driven by TOML
//! fixtures and the Layer 2 assertion DSL.
//!
//! These tests replace the multi-instruction sequence tests that used
//! to live in `tests/cpu_pbt.rs` (PUSH/POP round-trip, STS/LDS, BST↔BLD,
//! ADIW/SBIW, pointer post-inc/pre-dec, RET/IJMP/ICALL flow, LPM bare
//! R0, SUBI≡SUB equivalence). Single-instruction proptest coverage is
//! handled by the Layer 1 spec runner (`isa_spec_runner.rs`); these
//! fixtures cover composition — multi-instruction golden paths through
//! real AVR firmware ELFs, observed only via the SoC-pure `BoardSystem`
//! API and the assertion DSL.
//!
//! Each test loads a fixture from `tests/fixtures/firmware_signature/`,
//! builds the corresponding AVR assembly under `tests/firmware/` via
//! `essiun_testkit::firmware::build_avr_asm` (clang `--target=avr` +
//! `avr-ld`), runs it on a freshly constructed `Atmega328pSystem`, and
//! evaluates the fixture's `[[assertion]]` list against a
//! `BoardAssertContext`. Each fixture pins one composition pattern; the
//! fixture name matches the firmware name (`push_pop.toml` ↔
//! `push_pop.S`).

use std::path::PathBuf;

use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::board::{BoardSystem, GpioSnapshot, LedStates, LoadResult, Registers};
use essiun_core::time::Tick;
use essiun_testkit::firmware_fixture::{
    BoardAssertContext, FixtureFile, evaluate_all, parse_assertions,
};

// ---------------------------------------------------------------------------
// BoardSystem shim
// ---------------------------------------------------------------------------

/// `BoardSystem` implementation for raw `Atmega328pSystem` so test
/// bodies can reuse the testkit's fixture runner without pulling in
/// the `essiun-arduino-uno` board crate (which would create a cyclic
/// dev-dependency: arduino-uno depends on atmega328p).
struct RawAtmega328p(Atmega328pSystem);

impl BoardSystem for RawAtmega328p {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.0 = Atmega328pSystem::new();
        let (segments_loaded, bytes_loaded) = self.0.load_elf(data)?;
        Ok(LoadResult {
            segments_loaded,
            bytes_loaded,
            entry_point: 0, // AVR always starts at reset vector (flash 0x0000)
        })
    }

    fn step_one(&mut self) -> bool {
        self.0.step_one().is_some()
    }

    fn run_until(&mut self, limit: Tick) {
        while self.0.current_tick < limit && !self.0.is_halted() {
            if self.0.step_one().is_none() {
                break;
            }
        }
    }

    fn is_halted(&self) -> bool {
        self.0.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.0.halt_reason()
    }

    fn current_tick(&self) -> Tick {
        self.0.current_tick
    }

    fn sys_clk_hz(&self) -> u64 {
        16_000_000
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.0.usart0.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        LedStates::None
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot::<u32> {
            output: self.0.gpio.output_bitmask(),
            output_enable: self.0.gpio.output_enable_bitmask(),
            pin_count: 23,
        }
        .into()
    }

    fn debug_summary(&self) -> String {
        String::new()
    }

    fn profile_json(&self) -> String {
        "{}".to_string()
    }

    fn cpu_registers(&self) -> Box<dyn Registers> {
        Box::new(self.0.cpu.clone())
    }

    fn read_memory(&self, addr: u64, width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        self.0.read_memory_u64(addr, width)
    }
}

// ---------------------------------------------------------------------------
// Fixture loading helpers
// ---------------------------------------------------------------------------

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("firmware_signature")
        .join(format!("{name}.toml"))
}

fn build_firmware(name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), name)
}

/// Drive a single fixture through the Phase S-3 runner:
/// 1. Parse the TOML file.
/// 2. Build the AVR firmware ELF (skip the test if clang `--target=avr`
///    or avr-ld is unavailable).
/// 3. Load + run on a fresh `Atmega328pSystem`, honoring the fixture's
///    `run_until_tick` / `run_steps` limit.
/// 4. Evaluate every assertion and panic on the first failure.
fn run_fixture(name: &str) {
    let fixture =
        FixtureFile::from_path(fixture_path(name)).unwrap_or_else(|e| panic!("{name}.toml: {e}"));
    let assertions = parse_assertions(&fixture).unwrap_or_else(|e| panic!("{name}.toml: {e}"));

    let elf_data = match build_firmware(&fixture.firmware) {
        Some(d) => d,
        None => {
            eprintln!("skipping {name}: clang --target=avr / avr-ld not available");
            return;
        }
    };

    let mut board = RawAtmega328p(Atmega328pSystem::new());
    BoardSystem::load_elf(&mut board, &elf_data)
        .unwrap_or_else(|e| panic!("{name}: load_elf failed: {e}"));

    essiun_testkit::firmware_fixture::run_board_per_fixture(&mut board, &fixture)
        .unwrap_or_else(|e| panic!("{name}: {e}"));

    let ctx = BoardAssertContext::new(&board);
    let failures = evaluate_all(&assertions, &ctx);
    if !failures.is_empty() {
        let mut msg = format!("{} assertion(s) failed in {name}.toml:\n", failures.len());
        for (a, reason) in &failures {
            let label = a
                .name
                .as_deref()
                .map(|n| format!("'{}'", n))
                .unwrap_or_else(|| format!("'{}'", a.source));
            msg.push_str(&format!("  [{label}] {reason} (expr: {})\n", a.source));
        }
        panic!("{msg}");
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// Replaces `cpu_pbt::data_transfer::push_pop_roundtrip`. The firmware
/// runs a subroutine that PUSHes r16/r17/r18, clobbers them, then POPs
/// them in reverse order before RET — exercising PUSH/POP round-trip,
/// RCALL/RET flow, and SP↔io_regs balance.
#[test]
fn fixture_push_pop() {
    run_fixture("push_pop");
}

/// Replaces `cpu_pbt::arithmetic_sequences::inc_dec_roundtrip`. The
/// firmware exercises three representative bytes (0x00, 0x7F, 0xFF)
/// through `inc; dec` and asserts the value round-trips — pinning the
/// composition identity across two flag-modifying instructions.
#[test]
fn fixture_inc_dec_roundtrip() {
    run_fixture("inc_dec_roundtrip");
}

/// Replaces `cpu_pbt::arithmetic_sequences::subi_matches_sub`. For four
/// representative operand pairs the firmware runs SUBI on r16 and SUB
/// on r0/r1 from the same operands, capturing result + SREG to SRAM;
/// the fixture asserts byte-for-byte equivalence between the immediate
/// and register forms.
#[test]
fn fixture_subi_matches_sub() {
    run_fixture("subi_matches_sub");
}

/// Replaces `cpu_pbt::arithmetic_sequences::cp_flags_match_sub`. For
/// four representative operand pairs the firmware runs CP and SUB on
/// the same operands with a cleared SREG, captures the resulting SREG
/// byte for each, and the fixture asserts they are equal — pinning
/// "CP differs from SUB only in discarding the result, not in flags".
#[test]
fn fixture_cp_flags_match_sub() {
    run_fixture("cp_flags_match_sub");
}

/// Replaces `cpu_pbt::logic_sequences::swap_involution`. The proptest
/// asserted that two SWAPs on any byte return the original; this
/// fixture pins five representative cases (asymmetric, palindromic,
/// all-zero, all-ones, {0,F}) and witnesses both the round-trip and
/// the intermediate single-SWAP, so a buggy identity-SWAP would be
/// caught immediately.
#[test]
fn fixture_swap_involution() {
    run_fixture("swap_involution");
}

/// Replaces `cpu_pbt::data_transfer::sts_lds_roundtrip`. The firmware
/// stores two bytes to SRAM via `STS k, Rr` (2-word, 16-bit absolute
/// address) and reads them back via `LDS Rd, k` — exercising the
/// immediate-absolute-address bus path distinct from pointer LD/ST.
#[test]
fn fixture_lds_sts() {
    run_fixture("lds_sts");
}

/// Replaces `cpu_pbt::data_transfer::out_in_roundtrip`. The firmware
/// writes two bytes to PORTB / DDRB via `OUT a, Rr` and reads them
/// back via `IN Rd, a`, then re-reads PORTB to confirm IN idempotence
/// on the output latch — exercising the lower-I/O bus fabric path.
#[test]
fn fixture_out_in() {
    run_fixture("out_in");
}

/// Replaces `cpu_pbt::bit_ops_sequences::bst_bld_roundtrip`. The firmware
/// pins four representative (src bit, dst bit, init Rd) cases that together
/// cover both T-flag polarities and verify BLD preserves the untouched
/// bits of Rd whether T is 1 or 0.
#[test]
fn fixture_bst_bld_roundtrip() {
    run_fixture("bst_bld_roundtrip");
}

/// Replaces `cpu_pbt::bit_ops_sequences::bset_bclr_roundtrip`. The firmware
/// sweeps BSET 0..7 then BCLR 0..7, snapshotting SREG into r10..r17 and
/// r20..r27 between steps to prove monotonic progression in both phases
/// and a full round-trip identity (SREG: 0 → 0xFF → 0).
#[test]
fn fixture_bset_bclr_roundtrip() {
    run_fixture("bset_bclr_roundtrip");
}
/// Replaces `cpu_pbt::wide_arith_sequences::adiw_sbiw_roundtrip`. The
/// firmware drives two representative round-trips: r25:r24 with K=0x2A
/// (canonical pair, exercises inter-byte carry/borrow) and r31:r30 with
/// K=0x20 (covers the d∈{24,26,28,30} encoding axis the proptest never
/// hit). Both pairs must end bit-identical to their initial value, with
/// SP untouched.
#[test]
fn fixture_adiw_sbiw_roundtrip() {
    run_fixture("adiw_sbiw_roundtrip");
}

/// Replaces `cpu_pbt::displacement_sequences::std_ldd_y_roundtrip`.
/// The firmware sets Y = 0x0200, writes four distinct bytes via
/// STD Y+q at q ∈ {0, 1, 31, 63} (boundary points of the 6-bit
/// split-encoded displacement field), reads them back via LDD Y+q,
/// and asserts that Y is unchanged. Verifies STD/LDD round-trip
/// composition through SRAM and Y-invariance across displacement ops.
#[test]
fn fixture_std_ldd_y_roundtrip() {
    run_fixture("std_ldd_y_roundtrip");
}

/// Replaces `cpu_pbt::displacement_sequences::std_ldd_z_roundtrip`.
/// Same composition pattern as the Y variant but exercising the
/// Z-pointer encoding path (STD/LDD have a dedicated opcode bit
/// selecting Y vs Z). Y is intentionally not initialised so a
/// pointer-select decoding bug cannot silently pass.
#[test]
fn fixture_std_ldd_z_roundtrip() {
    run_fixture("std_ldd_z_roundtrip");
}

/// Replaces `cpu_pbt::pointer_ldst_sequences::st_y_inc`. The firmware
/// stores r0 via `st Y+` at Y=0x0200 and reads it back through `ldd Z+0`,
/// verifying that Y post-increments after the store and the byte lands
/// at the original base address.
#[test]
fn fixture_st_y_inc() {
    run_fixture("st_y_inc");
}

/// Replaces `cpu_pbt::pointer_ldst_sequences::ld_z_inc`. The firmware
/// stores r0 via STS at SRAM[0x0200] and loads it back via `ld Z+`
/// with Z=0x0200, verifying STS↔LD-Z+ visibility and Z post-increment.
#[test]
fn fixture_ld_z_inc() {
    run_fixture("ld_z_inc");
}

/// Replaces `cpu_pbt::pointer_ldst_sequences::st_y_dec`. The firmware
/// stores r0 via `st -Y` at Y=0x0201, verifying that Y pre-decrements
/// before the store (byte lands at SRAM[0x0200], not SRAM[0x0201]).
#[test]
fn fixture_st_y_dec() {
    run_fixture("st_y_dec");
}

/// Replaces `cpu_pbt::branch_sequences::ret_pops_pc`. The firmware
/// PUSHes a manually-constructed return frame (the word address of a
/// `landing` label, high byte first) and then executes a bare RET,
/// verifying that RET picks up PCH from the higher SP slot and PCL
/// from the lower slot — matching RCALL's frame layout.
#[test]
fn fixture_ret_pops_pc() {
    run_fixture("ret_pops_pc");
}

/// Replaces `cpu_pbt::branch_sequences::ijmp_jumps_to_z`. The firmware
/// loads Z with the word address of a `target` label and executes
/// IJMP, verifying PC ← Z and that IJMP does not touch the stack.
#[test]
fn fixture_ijmp_to_z() {
    run_fixture("ijmp_to_z");
}

/// Replaces `cpu_pbt::branch_sequences::icall_pushes_and_jumps_to_z`.
/// The firmware loads Z with a subroutine's word address and executes
/// ICALL. The subroutine then POPs the two stack bytes into r18 (low)
/// and r19 (high) so the assertions can pin the exact return address
/// ICALL pushed (proving both the jump and the call-frame contents).
#[test]
fn fixture_icall_to_z() {
    run_fixture("icall_to_z");
}

/// Replaces `cpu_pbt::lpm_sequences::lpm_bare_reads_into_r0`. The
/// firmware sets Z to the address of a flash byte (0xAB) and executes
/// the bare-form `LPM` (no operand). Bare LPM has an implicit-R0
/// destination and does NOT post-increment Z — distinct from the
/// `LPM Rd, Z+` form exercised by `lpm_table.S`. The fixture verifies
/// that r0 receives the flash byte end-to-end through ELF load + the
/// real program-memory image.
#[test]
fn fixture_lpm_bare() {
    run_fixture("lpm_bare");
}
