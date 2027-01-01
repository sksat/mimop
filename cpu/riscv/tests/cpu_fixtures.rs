mod support;
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, StepOutcome};
use serde::Deserialize;
use std::collections::BTreeMap;
use support::Ram;

#[derive(Deserialize)]
struct Suite {
    test: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    name: String,
    description: String,
    code: Vec<u32>,
    code_width: String,
    initial: State,
    expected: Expected,
    steps: Option<usize>,
    config: Option<String>,
}
#[derive(Deserialize, Default)]
struct State {
    pc: Option<u32>,
    regs: Option<BTreeMap<String, u32>>,
    csr: Option<BTreeMap<String, u32>>,
    memory: Option<Vec<Memory>>,
    irq: Option<String>,
    read_fault: Option<u32>,
    write_fault: Option<u32>,
}
#[derive(Deserialize)]
struct Memory {
    address: u32,
    bytes: Option<Vec<u8>>,
    words: Option<Vec<u32>>,
}
#[derive(Deserialize)]
struct Expected {
    pc: Option<u32>,
    regs: Option<BTreeMap<String, u32>>,
    csr: Option<BTreeMap<String, u32>>,
    memory: Option<Vec<Memory>>,
    outcome: Option<String>,
    mcause: Option<u32>,
    steps: Option<usize>,
}
fn reg(name: &str) -> usize {
    match name {
        "zero" => 0,
        "ra" => 1,
        "sp" => 2,
        "gp" => 3,
        "tp" => 4,
        "t0" => 5,
        "t1" => 6,
        "t2" => 7,
        "s0" | "fp" => 8,
        "s1" => 9,
        "a0" => 10,
        "a1" => 11,
        "a2" => 12,
        "a3" => 13,
        "a4" => 14,
        "a5" => 15,
        "a6" => 16,
        "a7" => 17,
        "s2" => 18,
        "s3" => 19,
        "s4" => 20,
        "s5" => 21,
        "s6" => 22,
        "s7" => 23,
        "s8" => 24,
        "s9" => 25,
        "s10" => 26,
        "s11" => 27,
        "t3" => 28,
        "t4" => 29,
        "t5" => 30,
        "t6" => 31,
        _ => name
            .strip_prefix('x')
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n < 32)
            .unwrap_or_else(|| panic!("unknown register {name}")),
    }
}
fn csr(name: &str) -> u16 {
    match name {
        "mstatus" => 0x300,
        "mcounteren" => 0x306,
        "menvcfg" => 0x30a,
        "menvcfgh" => 0x31a,
        "pmpcfg0" => 0x3a0,
        "pmpcfg1" => 0x3a1,
        "pmpcfg2" => 0x3a2,
        "pmpcfg3" => 0x3a3,
        "pmpcfgm0" => 0xbd0,
        "pmpaddr0" => 0x3b0,
        "misa" => 0x301,
        "mie" => 0x304,
        "mtvec" => 0x305,
        "mscratch" => 0x340,
        "mepc" => 0x341,
        "mcause" => 0x342,
        "mtval" => 0x343,
        "mip" => 0x344,
        "mcountinhibit" => 0x320,
        "mstatush" => 0x310,
        "mcycle" => 0xb00,
        "mcycleh" => 0xb80,
        "minstret" => 0xb02,
        "minstreth" => 0xb82,
        "cycle" => 0xc00,
        "cycleh" => 0xc80,
        "instret" => 0xc02,
        "instreth" => 0xc82,
        "mvendorid" => 0xf11,
        "marchid" => 0xf12,
        "mimpid" => 0xf13,
        "mhartid" => 0xf14,
        "mconfigptr" => 0xf15,
        _ => {
            if let Some(index) = name
                .strip_prefix("pmpaddr")
                .and_then(|n| n.parse::<u16>().ok())
                && index < 16
            {
                return 0x3b0 + index;
            }
            for (prefix, base) in [
                ("mhpmcounter", 0xb00u16),
                ("mhpmevent", 0x320),
                ("hpmcounter", 0xc00),
            ] {
                if let Some(rest) = name.strip_prefix(prefix) {
                    let (digits, high) = if let Some(digits) = rest.strip_suffix('h') {
                        (digits, 0x80)
                    } else {
                        (rest, 0)
                    };
                    if let Ok(index) = digits.parse::<u16>()
                        && (3..=31).contains(&index)
                        && (prefix != "mhpmevent" || high == 0)
                    {
                        return base + index + high;
                    }
                }
            }
            panic!("unknown CSR {name}")
        }
    }
}
fn load_memory(bus: &mut Ram, m: &Memory) {
    if let Some(bytes) = &m.bytes {
        bus.load(m.address, bytes)
    }
    if let Some(words) = &m.words {
        for (i, w) in words.iter().enumerate() {
            bus.load(m.address + (i as u32) * 4, &w.to_le_bytes())
        }
    }
}
#[test]
fn fixtures() {
    for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures")).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let suite: Suite = toml::from_str(&std::fs::read_to_string(&file).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        for case in suite.test {
            let mut bus = Ram::new();
            bus.fault_read32 = case.initial.read_fault;
            bus.fault_write32 = case.initial.write_fault;
            let pc = case.initial.pc.unwrap_or(0);
            if case.code_width == "halfwords" {
                for (i, h) in case.code.iter().enumerate() {
                    assert!(*h <= 0xffff, "{}: halfword out of range", case.name);
                    bus.load(pc + (i as u32) * 2, &(*h as u16).to_le_bytes())
                }
            } else if case.code_width == "words" {
                for (i, w) in case.code.iter().enumerate() {
                    bus.load(pc + (i as u32) * 4, &w.to_le_bytes())
                }
            } else {
                panic!("{}: unknown code_width {}", case.name, case.code_width)
            }
            for m in case.initial.memory.as_deref().unwrap_or(&[]) {
                load_memory(&mut bus, m)
            }
            let cfg = match case.config.as_deref() {
                None => Hazard3Config::default(),
                Some("rp2350") => Hazard3Config::rp2350(0),
                Some(other) => panic!("unknown configuration {other}"),
            };
            let mut hart = Hart::new(cfg);
            hart.set_pc(pc);
            for (r, v) in case.initial.regs.unwrap_or_default() {
                hart.set_reg(reg(&r), v)
            }
            for (c, v) in case.initial.csr.unwrap_or_default() {
                assert!(hart.csr_write_debug(csr(&c), v), "{}: {c}", case.name)
            }
            if let Some(irq) = case.initial.irq {
                hart.set_soft_irq(irq == "msip");
                hart.set_timer_irq(irq == "mtip");
                if irq == "meip" {
                    hart.set_irq(0, true);
                    hart.csr_write_debug(0xbe0, 1 << 16);
                }
                assert!(
                    matches!(irq.as_str(), "msip" | "mtip" | "meip"),
                    "{}: unknown irq",
                    case.name
                );
            }
            let mut cache = DecodeCache::new();
            let mut result = StepOutcome::Retired;
            for _ in 0..case.steps.or(case.expected.steps).unwrap_or(1) {
                result = hart.step(&mut bus, &(), &mut cache)
            }
            if let Some(outcome) = case.expected.outcome {
                let actual = match result {
                    StepOutcome::Retired => "retired",
                    StepOutcome::Trap { .. } => "trap",
                    StepOutcome::AmoRetry => "amo_retry",
                    StepOutcome::UnrecoverablePopret => "unrecoverable_popret",
                    StepOutcome::UnsupportedTriggerCsr { .. } => "unsupported_trigger_csr",
                    StepOutcome::Sleeping => "sleeping",
                };
                assert_eq!(actual, outcome, "{}: {}", case.name, case.description)
            }
            if let Some(v) = case.expected.pc {
                assert_eq!(hart.pc(), v, "{}", case.name)
            }
            if let Some(v) = case.expected.mcause {
                assert_eq!(result, StepOutcome::Trap { mcause: v }, "{}", case.name)
            }
            for (r, v) in case.expected.regs.unwrap_or_default() {
                assert_eq!(hart.reg(reg(&r)), v, "{}: {r}", case.name)
            }
            for (c, v) in case.expected.csr.unwrap_or_default() {
                assert_eq!(hart.csr_read_debug(csr(&c)), Some(v), "{}: {c}", case.name)
            }
            for m in case.expected.memory.as_deref().unwrap_or(&[]) {
                if let Some(bytes) = &m.bytes {
                    for (i, &v) in bytes.iter().enumerate() {
                        assert_eq!(
                            bus.bytes.get(&(m.address + i as u32)),
                            Some(&v),
                            "{} memory",
                            case.name
                        )
                    }
                }
                if let Some(words) = &m.words {
                    for (i, &v) in words.iter().enumerate() {
                        assert_eq!(
                            bus.word(m.address + (i as u32) * 4),
                            v,
                            "{} memory",
                            case.name
                        )
                    }
                }
            }
        }
    }
}
