use essiun_core::bus::MockBus;
use essiun_cortex_m::mainline::CortexM33;
use essiun_cortex_m::mainline::execute::{CpuError, execute_one};
use essiun_cortex_m::mainline::state::{CpuState as GenericCpuState, Registers};
type CpuState = GenericCpuState<CortexM33>;
use essiun_testkit::cpu_fixture::{self, ApsrFlags, CpuTestCase, load_cpu_tests};
use std::fs;
use std::path::Path;

const BUS_BASE: u32 = 0x2000_0000;
const BUS_SIZE: usize = 0x42000; // 264KB SRAM

/// Apply initial fixture state to emulator CpuState and MockBus.
fn apply_initial(state: &mut CpuState, bus: &mut MockBus, tc: &CpuTestCase) {
    let init = &tc.initial;

    macro_rules! set_reg {
        ($field:ident, $idx:expr) => {
            if let Some(v) = init.$field {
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
    if let Some(v) = init.r8 {
        state.write_reg(8, v);
    }
    if let Some(v) = init.r9 {
        state.write_reg(9, v);
    }
    if let Some(v) = init.r10 {
        state.write_reg(10, v);
    }
    if let Some(v) = init.r11 {
        state.write_reg(11, v);
    }
    if let Some(v) = init.r12 {
        state.write_reg(12, v);
    }

    if let Some(v) = init.sp {
        state.set_sp_main(v);
    }
    if let Some(v) = init.lr {
        state.set_lr(v);
    }
    if let Some(v) = init.pc {
        state.set_pc(v);
    }

    // Flags
    if let Some(ref flags) = init.flags {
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
        if let Some(v) = flags.q {
            state.apsr.q = v;
        }
        if let Some(v) = flags.ge {
            state.apsr.ge = v;
        }
    }

    // M33-specific registers
    if let Some(v) = init.basepri {
        state.basepri = v;
    }
    if let Some(v) = init.faultmask {
        state.faultmask = v;
    }
    if let Some(v) = init.primask {
        state.primask = v;
    }
    if let Some(v) = init.control {
        state.set_control(v);
    }

    // Load instruction bytes at PC
    let pc = state.pc();
    for (i, &hw) in tc.instruction.iter().enumerate() {
        let addr = pc + (i as u32) * 2;
        bus.load(addr, &hw.to_le_bytes());
    }

    // Load initial memory
    for region in &init.memory {
        let data = region.decode_data().expect("valid hex in fixture");
        bus.load(region.address, &data);
    }
}

/// Extract actual state into fixture CpuState for comparison.
fn extract_actual(
    state: &CpuState,
    bus: &MockBus,
    expected: &cpu_fixture::CpuState,
) -> cpu_fixture::CpuState {
    let mut actual = cpu_fixture::CpuState {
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
        lr: Some(state.lr()),
        pc: Some(state.pc()),
        flags: Some(ApsrFlags {
            n: Some(state.apsr.n),
            z: Some(state.apsr.z),
            c: Some(state.apsr.c),
            v: Some(state.apsr.v),
            q: Some(state.apsr.q),
            ge: Some(state.apsr.ge),
        }),
        basepri: Some(state.basepri),
        faultmask: Some(state.faultmask),
        primask: Some(state.primask),
        control: Some(state.control()),
        memory: Vec::new(),
    };

    // Extract memory regions that are expected
    for exp_region in &expected.memory {
        let data = bus.peek(exp_region.address, exp_region.decode_data().unwrap().len());
        actual.memory.push(cpu_fixture::MemoryRegion {
            address: exp_region.address,
            data: data.iter().map(|b| format!("{:02X}", b)).collect(),
        });
    }

    actual
}

/// Run a single test case.
fn run_test_case(tc: &CpuTestCase) -> Result<(), String> {
    let mut state = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(0x2004_0000);
            reg
        },
        ..Default::default()
    };
    let mut bus = MockBus::new(BUS_BASE, BUS_SIZE);

    apply_initial(&mut state, &mut bus, tc);

    match execute_one(&mut state, &mut bus, &()) {
        Ok(()) => {}
        Err(CpuError::Unimplemented(insn)) => {
            return Err(format!("unimplemented: {:?}", insn));
        }
        Err(e) => {
            return Err(format!("execution error: {:?}", e));
        }
    }

    let actual = extract_actual(&state, &bus, &tc.expected);
    let mismatches = cpu_fixture::compare_cpu_state(&tc.expected, &actual);

    if mismatches.is_empty() {
        Ok(())
    } else {
        let msgs: Vec<String> = mismatches.iter().map(|m| m.to_string()).collect();
        Err(msgs.join("; "))
    }
}

/// Run all test cases from a fixture file.
fn run_fixture_file(path: &Path) -> (usize, usize, Vec<String>) {
    let content = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
    let file = load_cpu_tests(&content)
        .unwrap_or_else(|e| panic!("failed to parse {}: {}", path.display(), e));

    let mut passed = 0;
    let mut failed = 0;
    let mut errors = Vec::new();

    for tc in &file.test {
        match run_test_case(tc) {
            Ok(()) => passed += 1,
            Err(msg) => {
                errors.push(format!(
                    "[{}] {}: {}",
                    path.file_name().unwrap().to_str().unwrap(),
                    tc.name,
                    msg
                ));
                failed += 1;
            }
        }
    }

    (passed, failed, errors)
}

macro_rules! fixture_test {
    ($name:ident, $file:expr) => {
        fixture_test!($name, "tests/fixtures/cpu", $file);
    };
    ($name:ident, $dir:expr, $file:expr) => {
        #[test]
        fn $name() {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join($dir).join($file);
            let (passed, failed, errors) = run_fixture_file(&path);
            if failed > 0 {
                panic!(
                    "{}/{} tests failed in {}:\n{}",
                    failed,
                    passed + failed,
                    $file,
                    errors.join("\n")
                );
            }
            println!("{}: {}/{} passed", $file, passed, passed + failed);
        }
    };
}

fixture_test!(exec_mov, "mov.toml");
fixture_test!(exec_add, "add.toml");
fixture_test!(exec_sub, "sub.toml");
fixture_test!(exec_cmp, "cmp.toml");
fixture_test!(exec_logic, "logic.toml");
fixture_test!(exec_shift, "shift.toml");
fixture_test!(exec_extend, "extend.toml");
fixture_test!(exec_load_store, "load_store.toml");
fixture_test!(exec_branch, "branch.toml");
fixture_test!(exec_misc, "misc.toml");
fixture_test!(exec_data_proc_32, "data_proc_32.toml");
fixture_test!(exec_data_proc_reg, "data_proc_reg.toml");
fixture_test!(exec_load_store_32, "load_store_32.toml");
fixture_test!(exec_branch_wide, "branch_wide.toml");
fixture_test!(exec_divide, "divide.toml");

// Thumb-32 integer ISA completion (R-4). These fixtures live in
// `cpu_spec_pending/` because their instruction families have no isa_spec
// entry yet; `toml_spec_coverage.rs` tracks them separately.
const SPEC_PENDING: &str = "tests/fixtures/cpu_spec_pending";
fixture_test!(exec_shift_extend_32, SPEC_PENDING, "shift_extend_32.toml");
fixture_test!(exec_multiply_32, SPEC_PENDING, "multiply_32.toml");
fixture_test!(
    exec_load_store_multiple_32,
    SPEC_PENDING,
    "load_store_multiple_32.toml"
);
fixture_test!(
    exec_load_store_dual_excl_32,
    SPEC_PENDING,
    "load_store_dual_excl_32.toml"
);
fixture_test!(exec_misc_32, SPEC_PENDING, "misc_32.toml");
fixture_test!(exec_dsp_32, SPEC_PENDING, "dsp_32.toml");
