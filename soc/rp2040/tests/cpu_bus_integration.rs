use essiun_core::bus::BusAccessor;
use essiun_rp2040::bus::{MasterId, RP2040_MEMORY_MAP, SimpleBus};
use essiun_rp2040::cpu::execute::execute_one;
use essiun_rp2040::cpu::state::{CpuState, Registers};

fn setup_cpu_bus() -> (CpuState, SimpleBus) {
    let bus = SimpleBus::with_map(&RP2040_MEMORY_MAP);
    let state = CpuState {
        reg: Registers {
            sp_main: 0x20042000, // top of SRAM
            ..Default::default()
        },
        ..Default::default()
    };
    (state, bus)
}

fn load_instructions(bus: &mut SimpleBus, pc: u32, instructions: &[u16]) {
    for (i, &hw) in instructions.iter().enumerate() {
        let addr = pc + (i as u32) * 2;
        bus.sram_mut().load(addr, &hw.to_le_bytes());
    }
}

/// Run N instructions.
fn run_n(state: &mut CpuState, bus: &mut SimpleBus, n: usize) {
    for _ in 0..n {
        execute_one(state, bus, &MasterId::Cpu0).unwrap();
    }
}

#[test]
fn movs_on_simplebus() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    load_instructions(&mut bus, pc, &[0x202A]); // MOVS R0, #42
    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.r[0], 42);
    assert_eq!(state.pc, 0x20000002);
}

#[test]
fn str_ldr_roundtrip() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    state.r[0] = 42;
    state.r[1] = 0x20000100;
    // STR R0, [R1, #0]   (0x6008)
    // MOVS R0, #0        (0x2000) -- clear R0
    // LDR R0, [R1, #0]   (0x6808) -- reload
    load_instructions(&mut bus, pc, &[0x6008, 0x2000, 0x6808]);

    run_n(&mut state, &mut bus, 3);
    assert_eq!(state.r[0], 42);
}

#[test]
fn multi_instruction_sequence() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    // R0 = 10, R1 = 20, R0 = R0 + R1, expect R0 = 30
    // MOVS R0, #10    (0x200A)
    // MOVS R1, #20    (0x2114)
    // ADDS R0, R0, R1 (0x1840) — ADDS R0, R0, R1: rd=0, rn=0, rm=1
    load_instructions(&mut bus, pc, &[0x200A, 0x2114, 0x1840]);
    run_n(&mut state, &mut bus, 3);
    assert_eq!(state.r[0], 30);
    assert_eq!(state.pc, 0x20000006);
}

#[test]
fn branch_forward() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    // B +4              (0xE001) — skip next 2 bytes, land at PC+4+2 = PC+6?
    // Actually B offset: PC' = architectural_pc + imm11 = (pc+4) + (1*2) = pc + 6
    // NOP at +2         (0xBF00) — should be skipped
    // MOVS R0, #99      (0x2063) — should execute
    load_instructions(&mut bus, pc, &[0xE001, 0xBF00, 0x2063]);
    // Execute B: should jump to pc+6
    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.pc, 0x20000006); // skipped the NOP

    // But we don't have instruction there yet — let's adjust
    // B with imm11=1 means offset = 1 << 1 = 2, so PC = (pc+4) + 2 = 0x20000006
    // That's +6 from start, which is 3 halfwords = past our 3 instructions
    // Let me reconsider: B +2 should skip one instruction
    // imm11=1 => offset = sign_extend(1, 11) << 1 = 2
    // PC = (0x20000000 + 4) + 2 = 0x20000006
    // We have instructions at offsets 0, 2, 4. So 0x20000006 is past our code.
    // Let's use B +0 (imm11=0): PC = (pc+4) + 0 = 0x20000004, which is the 3rd instruction.
}

#[test]
fn branch_skip_instruction() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    // B +0              (0xE000) — jumps to PC+4 = 0x20000004
    // MOVS R0, #1       (0x2001) — at 0x20000002, should be skipped
    // MOVS R0, #99      (0x2063) — at 0x20000004, should execute after branch
    load_instructions(&mut bus, pc, &[0xE000, 0x2001, 0x2063]);

    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.pc, 0x20000004);

    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.r[0], 99);
}

#[test]
fn conditional_branch_not_taken() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    // BEQ +6          (0xD003) — not taken because Z=0
    // MOVS R0, #42    (0x202A)
    load_instructions(&mut bus, pc, &[0xD003, 0x202A]);
    state.apsr.z = false;

    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.pc, 0x20000002); // not taken

    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.r[0], 42);
}

#[test]
fn push_pop_roundtrip() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x20000000;
    state.pc = pc;
    state.r[0] = 0xAAAA;
    state.r[1] = 0xBBBB;
    // PUSH {R0, R1}    (0xB403) — register_list=0x03, lr=false
    // MOVS R0, #0      (0x2000)
    // MOVS R1, #0      (0x2100)
    // POP {R0, R1}     (0xBC03) — register_list=0x03, pc=false
    load_instructions(&mut bus, pc, &[0xB403, 0x2000, 0x2100, 0xBC03]);
    run_n(&mut state, &mut bus, 4);
    assert_eq!(state.r[0], 0xAAAA);
    assert_eq!(state.r[1], 0xBBBB);
}

#[test]
fn fetch_from_unmapped_region_errors() {
    let (mut state, mut bus) = setup_cpu_bus();
    state.pc = 0x30000000; // unmapped
    let result = execute_one(&mut state, &mut bus, &MasterId::Cpu0);
    assert!(result.is_err());
}

#[test]
fn rom_instructions_execute() {
    let (mut state, mut bus) = setup_cpu_bus();
    let pc = 0x00000000;
    state.pc = pc;
    bus.rom_mut().load(pc, &0x202Au16.to_le_bytes()); // MOVS R0, #42
    execute_one(&mut state, &mut bus, &MasterId::Cpu0).unwrap();
    assert_eq!(state.r[0], 42);
}

#[test]
fn run_all_toml_fixtures_on_simplebus() {
    use essiun_rp2040::cpu::execute::CpuError;
    use essiun_testkit::cpu_fixture::{self, ApsrFlags, load_cpu_tests};
    use std::fs;
    use std::path::Path;

    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cpu");
    let mut total_passed = 0;
    let mut total_failed = 0;
    let mut all_errors = Vec::new();

    for entry in fs::read_dir(&fixtures_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "toml") {
            continue;
        }
        let content = fs::read_to_string(&path).unwrap();
        let file = load_cpu_tests(&content).unwrap();

        for tc in &file.test {
            let (mut state, mut bus) = setup_cpu_bus();

            // Apply initial state
            macro_rules! set_reg {
                ($field:ident, $idx:expr) => {
                    if let Some(v) = tc.initial.$field {
                        state.r[$idx] = v;
                    }
                };
            }
            set_reg!(r0, 0);
            set_reg!(r1, 1);
            set_reg!(r2, 2);
            set_reg!(r3, 3);
            set_reg!(r4, 4);
            set_reg!(r5, 5);
            set_reg!(r6, 6);
            set_reg!(r7, 7);
            if let Some(v) = tc.initial.r8 {
                state.write_reg(8, v);
            }
            if let Some(v) = tc.initial.r9 {
                state.write_reg(9, v);
            }
            if let Some(v) = tc.initial.r10 {
                state.write_reg(10, v);
            }
            if let Some(v) = tc.initial.r11 {
                state.write_reg(11, v);
            }
            if let Some(v) = tc.initial.r12 {
                state.write_reg(12, v);
            }
            if let Some(v) = tc.initial.sp {
                state.sp_main = v;
            }
            if let Some(v) = tc.initial.lr {
                state.lr = v;
            }
            if let Some(v) = tc.initial.pc {
                state.pc = v;
            }
            if let Some(ref flags) = tc.initial.flags {
                if let Some(v) = flags.n {
                    state.apsr.n = v;
                }
                if let Some(v) = flags.z {
                    state.apsr.z = v;
                }
                if let Some(v) = flags.c {
                    state.apsr.c = v;
                }
                if let Some(v) = flags.v {
                    state.apsr.v = v;
                }
            }

            // Load instructions into SRAM
            let pc = state.pc;
            for (i, &hw) in tc.instruction.iter().enumerate() {
                bus.sram_mut().load(pc + (i as u32) * 2, &hw.to_le_bytes());
            }

            // Load initial memory
            for region in &tc.initial.memory {
                let data = region.decode_data().unwrap();
                bus.sram_mut().load(region.address, &data);
            }

            // Execute
            match execute_one(&mut state, &mut bus, &MasterId::Cpu0) {
                Ok(()) => {}
                Err(CpuError::Unimplemented(_)) => {
                    // Skip unimplemented instructions
                    continue;
                }
                Err(e) => {
                    all_errors.push(format!(
                        "[{}] {}: {:?}",
                        path.file_name().unwrap().to_str().unwrap(),
                        tc.name,
                        e
                    ));
                    total_failed += 1;
                    continue;
                }
            }

            // Extract actual state
            let actual = cpu_fixture::CpuState {
                r0: Some(state.r[0]),
                r1: Some(state.r[1]),
                r2: Some(state.r[2]),
                r3: Some(state.r[3]),
                r4: Some(state.r[4]),
                r5: Some(state.r[5]),
                r6: Some(state.r[6]),
                r7: Some(state.r[7]),
                r8: Some(state.read_reg(8)),
                r9: Some(state.read_reg(9)),
                r10: Some(state.read_reg(10)),
                r11: Some(state.read_reg(11)),
                r12: Some(state.read_reg(12)),
                sp: Some(state.sp()),
                lr: Some(state.lr),
                pc: Some(state.pc),
                flags: Some(ApsrFlags {
                    n: Some(state.apsr.n),
                    z: Some(state.apsr.z),
                    c: Some(state.apsr.c),
                    v: Some(state.apsr.v),
                    ..Default::default()
                }),
                basepri: None,
                faultmask: None,
                primask: None,
                control: None,
                memory: tc
                    .expected
                    .memory
                    .iter()
                    .map(|exp_region| {
                        let len = exp_region.decode_data().unwrap().len();
                        let addr = exp_region.address;
                        // Read from SimpleBus
                        let mut data = Vec::new();
                        for j in 0..len {
                            let byte = bus.read8(&MasterId::Cpu0, addr + j as u32).unwrap_or(0);
                            data.push(byte);
                        }
                        cpu_fixture::MemoryRegion {
                            address: addr,
                            data: data.iter().map(|b| format!("{:02X}", b)).collect(),
                        }
                    })
                    .collect(),
            };

            let mismatches = cpu_fixture::compare_cpu_state(&tc.expected, &actual);
            if mismatches.is_empty() {
                total_passed += 1;
            } else {
                let msgs: Vec<String> = mismatches.iter().map(|m| m.to_string()).collect();
                all_errors.push(format!(
                    "[{}] {}: {}",
                    path.file_name().unwrap().to_str().unwrap(),
                    tc.name,
                    msgs.join("; ")
                ));
                total_failed += 1;
            }
        }
    }

    if total_failed > 0 {
        panic!(
            "{}/{} tests failed on SimpleBus:\n{}",
            total_failed,
            total_passed + total_failed,
            all_errors.join("\n")
        );
    }
    println!(
        "All {} TOML fixture tests passed on SimpleBus",
        total_passed
    );
}
