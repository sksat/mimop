use essiun_cortex_m::mainline::decode::{DecodedInsn, decode};
use essiun_cortex_m::mainline::decode_cache::{DecodeCache, decode_for};
use essiun_cortex_m::mainline::execute::{CpuError, execute_one, execute_one_cached};
use essiun_cortex_m::mainline::{CortexM3, CortexM4F, CortexM7, CortexM33, MainlineProfile};

#[path = "support/profile_bus.rs"]
mod profile_bus;
use profile_bus::{BASE, setup, step, with_bus};

#[test]
fn profile_admission_fixture() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/profile/mainline_admission.toml");
    let contents = std::fs::read_to_string(&path).unwrap();
    let fixture: toml::Value = toml::from_str(&contents).unwrap();
    for case in fixture["test"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let words: Vec<u16> = case["halfwords"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| u16::try_from(word.as_integer().unwrap()).unwrap())
            .collect();
        let hw1 = words[0];
        let hw2 = words.get(1).copied();
        let neutral = decode(hw1, hw2).unwrap();
        let m33 = match case["m33"].as_str().unwrap() {
            "accept" => {
                assert_ne!(
                    neutral,
                    DecodedInsn::Undefined { halfword: hw1 },
                    "{name}: bad fixture encoding"
                );
                neutral
            }
            "undefined" => DecodedInsn::Undefined { halfword: hw1 },
            other => panic!("{name}: invalid expectation {other}"),
        };
        assert_eq!(decode_for::<CortexM33>(hw1, hw2).unwrap(), m33, "{name}");
        check_admission::<CortexM7>(name, &words, neutral, case["m7"].as_str().unwrap());
        if case["class"].as_str() == Some("fpv5-dp") {
            assert_eq!(neutral, DecodedInsn::Undefined { halfword: hw1 }, "{name}");
            check_admission::<CortexM33>(name, &words, neutral, "undefined");
        }
        check_admission::<CortexM4F>(name, &words, neutral, case["m4f"].as_str().unwrap());
        check_admission::<CortexM3>(name, &words, neutral, case["m3"].as_str().unwrap());
    }
}

fn check_admission<P: MainlineProfile>(
    name: &str,
    words: &[u16],
    neutral: DecodedInsn,
    expectation: &str,
) {
    let halfword = words[0];
    let decoded = decode_for::<P>(halfword, words.get(1).copied()).unwrap();
    let (expected, fault) = match expectation {
        "accept-fp64" => {
            assert!(
                matches!(decoded, DecodedInsn::Fp64(_)),
                "{name}: {decoded:?}"
            );
            return;
        }
        "accept" => {
            assert_eq!(decoded, neutral, "{name}: {:?}", P::default());
            return;
        }
        "undefined" => (
            DecodedInsn::Undefined { halfword },
            CpuError::UndefinedInstruction { halfword },
        ),
        "nocp" => (
            DecodedInsn::CoprocStub {
                rt: None,
                rt2: None,
            },
            CpuError::NoCoprocessor,
        ),
        other => panic!("{name}: invalid expectation {other}"),
    };
    assert_eq!(decoded, expected, "{name}: {:?}", P::default());
    let (mut state, mut bus) = with_bus::<P>(words, 0);
    let mut cache = DecodeCache::new();
    for (pass, cached) in [false, true, true].into_iter().enumerate() {
        assert_eq!(
            step(&mut state, &mut bus, cached, &mut cache).unwrap_err(),
            fault,
            "{name}: {:?} pass {pass}",
            P::default()
        );
    }
}

#[test]
fn admission_rejects_v8_and_fpv5_only() {
    let reject = [
        (0xE8D1, 0x0F8F), // LDA
        (0xE8C1, 0x0FAF), // STL
        (0xE8D0, 0x1FEF), // LDAEX
        (0xE8C0, 0x1FE2), // STLEX
        (0xE840, 0xF100), // TT
        (0xFE00, 0x0A81), // VSEL
        (0xFE80, 0x0A81), // VMAXNM
        (0xFECF, 0xFA6E), // VMINNM
        (0xEEB6, 0x0A60), // VRINTR
        (0xEEB6, 0x1AE1), // VRINTZ
        (0xEEB7, 0x2A62), // VRINTX
        (0xFEBC, 0x0AE0), // VCVTA
    ];
    for (hw1, hw2) in reject {
        assert_ne!(
            decode(hw1, Some(hw2)).unwrap(),
            DecodedInsn::Undefined { halfword: hw1 }
        );
        assert_eq!(
            decode_for::<CortexM4F>(hw1, Some(hw2)).unwrap(),
            DecodedInsn::Undefined { halfword: hw1 }
        );
        assert_eq!(
            decode_for::<CortexM33>(hw1, Some(hw2)),
            decode(hw1, Some(hw2))
        );
        for cached in [false, true] {
            let (mut state, mut bus) = setup::<CortexM4F>(&[hw1, hw2]);
            if cached {
                let mut cache = DecodeCache::<CortexM4F>::new();
                for _ in 0..2 {
                    assert_eq!(
                        execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut cache),
                        Err(CpuError::UndefinedInstruction { halfword: hw1 })
                    );
                }
            } else {
                assert_eq!(
                    execute_one(&mut state, &mut bus, &()),
                    Err(CpuError::UndefinedInstruction { halfword: hw1 })
                );
            }
            assert_eq!(state.pc(), BASE);
            let (mut m33, mut m33_bus) = with_bus::<CortexM33>(&[hw1, hw2], 0x00F0_0000);
            let mut m33_cache = DecodeCache::<CortexM33>::new();
            m33.r[0] = BASE + 0x200;
            m33.r[1] = BASE + 0x200;
            m33.s[0] = 1.0f32.to_bits();
            m33.s[1] = 2.0f32.to_bits();
            m33.s[2] = 3.0f32.to_bits();
            m33_bus.ram.load(BASE + 0x200, &7u32.to_le_bytes());
            step(&mut m33, &mut m33_bus, cached, &mut m33_cache).unwrap();
            assert_eq!(m33.pc(), BASE + 4);
        }
    }
}

#[test]
fn admitted_fp_and_fpv5_fault_priority() {
    for cached in [false, true] {
        for (words, expected) in [
            (
                [0xFE80, 0x0A81],
                CpuError::UndefinedInstruction { halfword: 0xFE80 },
            ),
            ([0xEE30, 0x0A00], CpuError::NoCoprocessor),
        ] {
            let (mut state, mut bus) = with_bus::<CortexM4F>(&words, 0);
            let mut cache = DecodeCache::<CortexM4F>::new();
            assert_eq!(
                step(&mut state, &mut bus, cached, &mut cache),
                Err(expected)
            );
        }
        let (mut state, mut bus) = with_bus::<CortexM33>(&[0xFE80, 0x0A81], 0x00F0_0000);
        let mut cache = DecodeCache::<CortexM33>::new();
        state.s[1] = 1.0f32.to_bits();
        state.s[2] = 2.0f32.to_bits();
        step(&mut state, &mut bus, cached, &mut cache).unwrap();
        assert_eq!(state.pc(), BASE + 4);
    }
}

#[test]
fn absent_coprocessors_fault_without_writeback() {
    for cached in [false, true] {
        for (cp, hw2) in [
            (0, 0x3018),
            (7, 0x3718),
            (8, 0x3818),
            (9, 0x3918),
            (12, 0x3C18),
            (15, 0x3F18),
        ] {
            let (mut state, mut bus) = with_bus::<CortexM4F>(&[0xEE10, hw2], u32::MAX);
            let mut cache = DecodeCache::<CortexM4F>::new();
            state.r[3] = 0xDEAD_BEEF;
            for _ in 0..2 {
                assert_eq!(
                    step(&mut state, &mut bus, cached, &mut cache),
                    Err(CpuError::NoCoprocessor),
                    "CP{cp}"
                );
                assert_eq!(state.r[3], 0xDEAD_BEEF);
                assert_eq!(state.pc(), BASE);
            }
        }
        for words in [
            [0xEE00, 0x3010], // MCR
            [0xFE22, 0x5093], // MCR2
            [0xFE11, 0x6772], // MRC2
            [0xEC42, 0x1040], // MCRR
            [0xEC54, 0x2008], // MRRC
            [0xFC48, 0x7426], // MCRR2
            [0xFC5A, 0x9537], // MRRC2
            [0xEE32, 0x1483], // CDP
            [0xFE13, 0x25A4], // CDP2
            [0xED81, 0x0404], // STC
            [0xED11, 0x0404], // LDC
            [0xFD81, 0x0404], // STC2
            [0xFD11, 0x0404], // LDC2
        ] {
            let (mut state, mut bus) = with_bus::<CortexM4F>(&words, u32::MAX);
            let mut cache = DecodeCache::<CortexM4F>::new();
            let before = state.r;
            assert_eq!(
                step(&mut state, &mut bus, cached, &mut cache),
                Err(CpuError::NoCoprocessor),
                "{words:04X?}"
            );
            assert_eq!(state.r, before);
            assert_eq!(state.pc(), BASE);
        }
    }
}

#[test]
fn v7_special_registers_are_raz_wi() {
    for cached in [false, true] {
        for (sysm, field) in [(10u16, 0), (11, 1), (20, 2)] {
            let words = [0xF380, 0x8800 | sysm, 0xF3EF, 0x8100 | sysm];
            let (mut state, mut bus) = with_bus::<CortexM4F>(&words, 0);
            let mut cache = DecodeCache::<CortexM4F>::new();
            state.r[0] = 0xFFFF_FFFF;
            step(&mut state, &mut bus, cached, &mut cache).unwrap();
            step(&mut state, &mut bus, cached, &mut cache).unwrap();
            match field {
                0 => assert_eq!((state.msplim, state.r[1]), (0, 0)),
                1 => assert_eq!((state.psplim, state.r[1]), (0, 0)),
                _ => assert_eq!(state.r[1], 0x7),
            }
        }
        let (mut state, mut bus) = with_bus::<CortexM33>(&[0xF380, 0x880A, 0xF3EF, 0x810A], 0);
        let mut cache = DecodeCache::<CortexM33>::new();
        state.r[0] = 0x2000_0100;
        step(&mut state, &mut bus, cached, &mut cache).unwrap();
        step(&mut state, &mut bus, cached, &mut cache).unwrap();
        assert_eq!((state.msplim, state.r[1]), (0x2000_0100, 0x2000_0100));
        let (mut state, mut bus) = with_bus::<CortexM33>(&[0xF380, 0x8814, 0xF3EF, 0x8114], 0);
        let mut cache = DecodeCache::<CortexM33>::new();
        state.set_control(0x08);
        state.r[0] = 0x07;
        step(&mut state, &mut bus, cached, &mut cache).unwrap();
        step(&mut state, &mut bus, cached, &mut cache).unwrap();
        assert_eq!(state.r[1], 0x0f);
    }
}

#[test]
fn v7_stack_limit_check_is_inert_and_nonsecure_sysm_is_undefined() {
    for cached in [false, true] {
        let (mut state, mut bus) = with_bus::<CortexM4F>(&[0xB401], 0);
        let mut cache = DecodeCache::<CortexM4F>::new();
        state.set_sp_main(BASE + 0x400);
        state.msplim = BASE + 0x400;
        state.r[0] = 0x1234_5678;
        assert_eq!(state.sp_limit(true), 0);
        step(&mut state, &mut bus, cached, &mut cache).unwrap();
        assert_eq!(bus.ram.peek_u32(BASE + 0x3FC), 0x1234_5678);
        let (mut state, mut bus) = with_bus::<CortexM4F>(&[0xF3EF, 0x808A], 0);
        let mut cache = DecodeCache::<CortexM4F>::new();
        assert_eq!(
            step(&mut state, &mut bus, cached, &mut cache),
            Err(CpuError::UndefinedInstruction { halfword: 0xF3EF })
        );
        assert_eq!(
            decode_for::<CortexM33>(0xF3EF, Some(0x808A)),
            decode(0xF3EF, Some(0x808A))
        );
    }
}

#[test]
fn it_skip_keeps_rejected_thumb32_width() {
    for cached in [false, true] {
        let (mut state, mut bus) = setup::<CortexM4F>(&[0xBF08, 0xFE80, 0x0A81, 0xBF00]);
        state.apsr.z = false;
        let mut cache = DecodeCache::<CortexM4F>::new();
        for _ in 0..2 {
            state.set_pc(BASE);
            state.it_state = 0;
            if cached {
                execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut cache).unwrap();
                execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut cache).unwrap();
            } else {
                execute_one(&mut state, &mut bus, &()).unwrap();
                execute_one(&mut state, &mut bus, &()).unwrap();
            }
            assert_eq!(state.pc(), BASE + 6);
        }
        let (mut state, mut bus) = setup::<CortexM4F>(&[0xBF08, 0xFA91, 0xF012]);
        state.apsr.z = false;
        if cached {
            let mut cache = DecodeCache::<CortexM4F>::new();
            execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut cache).unwrap();
            execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut cache).unwrap();
        } else {
            execute_one(&mut state, &mut bus, &()).unwrap();
            execute_one(&mut state, &mut bus, &()).unwrap();
        }
        assert_eq!(state.pc(), BASE + 6);
    }
}

#[test]
fn ordinary_v7_integer_dsp_and_exclusive_program_agrees() {
    let words = [
        0x2003, // MOVS r0, #3
        0x3001, // ADDS r0, #1
        0xFB21, 0x3002, // SMLAD r0, r1, r2, r3
        0xE854, 0x5F00, // LDREX r5, [r4]
        0xE844, 0x5600, // STREX r6, r5, [r4]
    ];
    for cached in [false, true] {
        let run_m4 = || {
            let (mut state, mut bus) = with_bus::<CortexM4F>(&words, 0);
            let mut cache = DecodeCache::<CortexM4F>::new();
            state.r[1] = 0x0002_0003;
            state.r[2] = 0x0004_0005;
            state.r[3] = 7;
            state.r[4] = BASE + 0x200;
            bus.ram.load(BASE + 0x200, &0x1234_5678u32.to_le_bytes());
            for _ in 0..5 {
                step(&mut state, &mut bus, cached, &mut cache).unwrap();
            }
            (
                state.r,
                state.pc(),
                state.apsr.q,
                bus.ram.peek_u32(BASE + 0x200),
            )
        };
        let run_m33 = || {
            let (mut state, mut bus) = with_bus::<CortexM33>(&words, 0);
            let mut cache = DecodeCache::<CortexM33>::new();
            state.r[1] = 0x0002_0003;
            state.r[2] = 0x0004_0005;
            state.r[3] = 7;
            state.r[4] = BASE + 0x200;
            bus.ram.load(BASE + 0x200, &0x1234_5678u32.to_le_bytes());
            for _ in 0..5 {
                step(&mut state, &mut bus, cached, &mut cache).unwrap();
            }
            (
                state.r,
                state.pc(),
                state.apsr.q,
                bus.ram.peek_u32(BASE + 0x200),
            )
        };
        assert_eq!(run_m4(), run_m33());
    }
}

#[test]
fn ordinary_fpv4_program_agrees() {
    let words = [
        0xEE30, 0x0A20, // VADD.F32 S0, S0, S1
        0xEE00, 0x0A20, // VMLA.F32 S0, S0, S1
        0xEEA0, 0x0A20, // VFMA.F32 S0, S0, S1
        0xEEBD, 0x0A60, // VCVTR.S32.F32 S0, S1
        0xEEB2, 0x0A60, // VCVTB.F32.F16 S0, S1
    ];
    for chunk in words.chunks_exact(2) {
        assert_ne!(
            decode_for::<CortexM4F>(chunk[0], Some(chunk[1])).unwrap(),
            DecodedInsn::Undefined { halfword: chunk[0] }
        );
    }
    for cached in [false, true] {
        let run_m4 = || {
            let (mut state, mut bus) = with_bus::<CortexM4F>(&words, 0x00F0_0000);
            let mut cache = DecodeCache::<CortexM4F>::new();
            state.s[0] = 1.0f32.to_bits();
            state.s[1] = 2.0f32.to_bits();
            for _ in 0..5 {
                step(&mut state, &mut bus, cached, &mut cache).unwrap();
            }
            (state.s, state.fpscr, state.pc())
        };
        let run_m33 = || {
            let (mut state, mut bus) = with_bus::<CortexM33>(&words, 0x00F0_0000);
            let mut cache = DecodeCache::<CortexM33>::new();
            state.s[0] = 1.0f32.to_bits();
            state.s[1] = 2.0f32.to_bits();
            for _ in 0..5 {
                step(&mut state, &mut bus, cached, &mut cache).unwrap();
            }
            (state.s, state.fpscr, state.pc())
        };
        assert_eq!(run_m4(), run_m33());
    }
}

/// VLSTM / VLLDM are ARMv8-M only: on M4F they are an architectural
/// UNDEFINSTR, while on the M33 they stay an emulator stop (unmodelled
/// Secure lazy-FP instructions, `cpu::unmodelled`). The LDRH-to-PC memory
/// hint exists on both architectures and stops on both.
#[test]
fn v8_only_unmodelled_space_is_undefined_on_m4f() {
    for cached in [false, true] {
        for (hw1, hw2) in [(0xEC20, 0x0A00), (0xEC31, 0x0A00)] {
            let (mut state, mut bus) = with_bus::<CortexM4F>(&[hw1, hw2], 0x00F0_0000);
            let mut cache = DecodeCache::<CortexM4F>::new();
            assert_eq!(
                step(&mut state, &mut bus, cached, &mut cache),
                Err(CpuError::UndefinedInstruction { halfword: hw1 })
            );
            let (mut state, mut bus) = with_bus::<CortexM33>(&[hw1, hw2], 0x00F0_0000);
            let mut cache = DecodeCache::<CortexM33>::new();
            assert_eq!(
                step(&mut state, &mut bus, cached, &mut cache),
                Err(CpuError::UnmodelledInstruction { hw1, hw2 })
            );
        }
        let (hw1, hw2) = (0xF8B0, 0xF000); // LDRH.W PC, [R0]
        let (mut state, mut bus) = with_bus::<CortexM4F>(&[hw1, hw2], 0);
        let mut cache = DecodeCache::<CortexM4F>::new();
        assert_eq!(
            step(&mut state, &mut bus, cached, &mut cache),
            Err(CpuError::UnmodelledInstruction { hw1, hw2 })
        );
    }
}

#[test]
fn m7_identification_registers() {
    assert_eq!(CortexM7::CPUID, 0x411f_c271);
    assert_eq!(CortexM7::MVFR0, 0x1011_0221);
    assert_eq!(CortexM7::MVFR1, 0x1200_0011);
    assert_eq!(CortexM7::MVFR2, 0x40);
    assert_eq!(CortexM7::MVFR0 & 15, 1, "A_SIMD registers (D16)");
    assert_eq!((CortexM7::MVFR0 >> 4) & 15, 2, "single precision");
    assert_eq!((CortexM7::MVFR0 >> 8) & 15, 2, "double precision");
    assert!(CortexM7::FPU.has_double());
}

/// cargo test --release -j 4 -p essiun-cortex-m --test v7em_profile -- --ignored
#[cfg(not(debug_assertions))]
#[test]
#[ignore = "full coprocessor space"]
fn m7_coprocessor_space() {
    use DecodedInsn::{CoprocStub, Fp64, Undefined};
    let (mut shared, mut dp) = (0, 0);
    for hw1 in (0xec00..=0xefff).chain(0xfc00..=0xffff) {
        for hw2 in 0..=u16::MAX {
            let m7 = decode_for::<CortexM7>(hw1, Some(hw2)).unwrap();
            let m4 = decode_for::<CortexM4F>(hw1, Some(hw2)).unwrap();
            if m7 == m4 {
                continue;
            }
            let m33 = decode_for::<CortexM33>(hw1, Some(hw2)).unwrap();
            match (m4, m7) {
                (Undefined { .. }, Fp64(_)) => dp += 1,
                (
                    Undefined { .. }
                    | CoprocStub {
                        rt: None,
                        rt2: None,
                    },
                    _,
                ) if m7 == m33 => shared += 1,
                _ => panic!(
                    "{hw1:04x} {hw2:04x}: M4F {m4:?}, M7 {m7:?}, M33 {m33:?}, shared={shared}, dp={dp}"
                ),
            }
        }
    }
    println!("M7 == M33 != M4F: {shared}, Fp64: {dp}");
    assert_eq!((shared, dp), (211_968, 98_656));
}

#[test]
fn fpv5_dp_decode_fixture() {
    #[derive(serde::Deserialize)]
    struct Corpus {
        test: Vec<Case>,
    }
    #[derive(serde::Deserialize)]
    struct Case {
        name: String,
        asm: String,
        halfwords: [u16; 2],
        expect: String,
    }
    let corpus: Corpus =
        toml::from_str(include_str!("fixtures/profile/fpv5_dp_decode.toml")).unwrap();
    for Case {
        name,
        asm,
        halfwords: [hi, lo],
        expect,
    } in corpus.test
    {
        let decoded = decode_for::<CortexM7>(hi, Some(lo)).unwrap();
        let DecodedInsn::Fp64(x) = decoded else {
            panic!("{name} ({asm}): {decoded:?}");
        };
        assert_eq!(format!("{x:?}"), expect, "{name} ({asm})");
    }
}
