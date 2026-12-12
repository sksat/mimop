use essiun_core::bus::{BusAccessor, BusError, MockBus};
use essiun_cortex_m::mainline::{
    CortexM3, CortexM4F, MainlineProfile,
    coproc_access::CPACR_ADDR,
    decode_cache::DecodeCache,
    execute::{CpuError, FusedState, execute_one, execute_one_cached},
    fetch_policy::DirectFetch,
    fused::execute_one_cached_classified,
    state::CpuState,
};

const BASE: u32 = 0x2000_0000;

fn setup<P: MainlineProfile>(words: &[u16]) -> (CpuState<P>, MockBus) {
    let mut bus = MockBus::new(BASE, 0x1000);
    for (i, hw) in words.iter().enumerate() {
        bus.load(BASE + i as u32 * 2, &hw.to_le_bytes());
    }
    let mut state = CpuState::default();
    state.set_pc(BASE);
    (state, bus)
}

fn undefined(words: &[u16]) {
    let (mut state, mut bus) = setup::<CortexM3>(words);
    assert_eq!(
        execute_one(&mut state, &mut bus, &()),
        Err(CpuError::UndefinedInstruction { halfword: words[0] }),
        "{words:04x?}"
    );
    assert_eq!(state.pc(), BASE);
}

#[test]
fn dsp_requires_v7em() {
    for words in [
        [0xfa91, 0xf002], // SADD16
        [0xfa82, 0xf081], // QADD
        [0xf321, 0x0007], // SSAT16
        [0xfaa1, 0xf082], // SEL
        [0xfb71, 0xf002], // USAD8
        [0xeac1, 0x0002], // PKHBT
        [0xfa2f, 0xf081], // SXTB16
        [0xfa21, 0xf082], // SXTAB16
        [0xfb11, 0xf002], // SMULBB
        [0xfb11, 0x3002], // SMLABB
        [0xfb31, 0xf002], // SMULWB
        [0xfbc2, 0x0183], // SMLALBB
        [0xfb21, 0xf002], // SMUAD
        [0xfbc2, 0x01c3], // SMLALD
        [0xfb51, 0xf002], // SMMUL
    ] {
        m4_only(words);
    }
}

fn m4_only(words: [u16; 2]) {
    undefined(&words);
    let (mut state, mut bus) = setup::<CortexM4F>(&words);
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.pc(), BASE + 4);
}

#[test]
fn umaal_requires_v7em() {
    m4_only([0xfbe2, 0x0163]);
}

#[test]
fn extend_and_add_requires_v7em() {
    m4_only([0xfa41, 0xf082]); // SXTAB
    m4_only([0xfa11, 0xf082]); // UXTAH
}

#[test]
fn base_integer_results() {
    for (words, input, expected) in [
        ([0xfa4f, 0xf081], 0x80, 0xffff_ff80),              // SXTB.W
        ([0xfa1f, 0xf081], 0x1ffff, 0xffff),                // UXTH.W
        ([0xf301, 0x0007], 200, 127),                       // SSAT
        ([0xf381, 0x0007], u32::MAX, 0),                    // USAT
        ([0xfb91, 0xf0f2], (-9i32) as u32, (-4i32) as u32), // SDIV
        ([0xfbb1, 0xf0f2], u32::MAX, 0x7fff_ffff),          // UDIV
        ([0xfab1, 0xf081], 8, 28),                          // CLZ
        ([0xfa91, 0xf0a1], 1, 0x8000_0000),                 // RBIT
        ([0xfb01, 0x3012], 3, 4),                           // MLS
        ([0xf361, 0x1007], 0x1b, 0xb1),                     // BFI
        ([0xf3c1, 0x1003], 0xab, 10),                       // UBFX
    ] {
        let (mut state, mut bus) = setup::<CortexM3>(&words);
        state.r[..4].copy_from_slice(&[1, input, 2, 10]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[0], expected, "{words:04x?}");
    }
}

#[test]
fn base_long_multiply() {
    for (hw1, lo, hi) in [(0xfb81, 0xffff_fffe, u32::MAX), (0xfbe1, 0, 5)] {
        let (mut state, mut bus) = setup::<CortexM3>(&[hw1, 0x0302]);
        state.r[..4].copy_from_slice(&[2, u32::MAX, 2, 3]);
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!((state.r[0], state.r[3]), (lo, hi));
    }
}

#[test]
fn exclusive_round_trip() {
    let (mut state, mut bus) = setup::<CortexM3>(&[0xe854, 0x5f00, 0xe844, 0x5600]);
    state.r[4] = BASE + 0x200;
    bus.load(state.r[4], &42u32.to_le_bytes());
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.r[5], 42);
    state.r[5] = 43;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.r[6], 0);
    assert_eq!(bus.peek_u32(state.r[4]), 43);
}

#[test]
fn table_branch() {
    let (mut state, mut bus) = setup::<CortexM3>(&[0xe8d1, 0xf002]);
    state.r[1] = BASE + 0x200;
    state.r[2] = 1;
    bus.load(state.r[1], &[0, 3]);
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.pc(), BASE + 10);
}

#[test]
fn security_encodings_are_undefined() {
    undefined(&[0x4704]);
    undefined(&[0x4784]);
    undefined(&[0xe97f, 0xe97f]);
    undefined(&[0xec20, 0x0a00]); // VLSTM
    undefined(&[0xec31, 0x0a00]); // VLLDM
    undefined(&[0xf3ef, 0x808a]);
    undefined(&[0xf380, 0x888a]);
}

#[test]
fn acquire_release_are_undefined() {
    undefined(&[0xe8d1, 0x0f8f]);
    undefined(&[0xe8c1, 0x0faf]);
}

#[test]
fn stack_limits_and_fpca_are_raz_wi() {
    for (sysm, expected) in [(10, 0), (11, 0), (20, 3)] {
        let (mut state, mut bus) =
            setup::<CortexM3>(&[0xf380, 0x8800 | sysm, 0xf3ef, 0x8100 | sysm]);
        state.r[0] = u32::MAX;
        execute_one(&mut state, &mut bus, &()).unwrap();
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[1], expected);
        assert_eq!(
            (state.msplim, state.psplim, state.control()),
            (0, 0, expected as u8)
        );
    }
}

#[test]
fn skipped_dsp_keeps_thumb32_width() {
    let (mut state, mut bus) = setup::<CortexM3>(&[0xbf08, 0xfa91, 0xf002]);
    let mut cache = DecodeCache::new();
    for cached in [false, true, true] {
        state.set_pc(BASE);
        state.apsr.z = false;
        for _ in 0..2 {
            if cached {
                execute_one_cached(&mut state, &mut bus, &(), &mut (), &mut cache).unwrap();
            } else {
                execute_one(&mut state, &mut bus, &()).unwrap();
            }
        }
        assert_eq!(state.pc(), BASE + 6);
        assert_eq!(state.it_state, 0);
    }
}

struct TestBus {
    ram: MockBus,
    cpacr_reads: usize,
}

impl<Ctx> BusAccessor<Ctx> for TestBus {
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        self.ram.read8(ctx, address)
    }
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.ram.read16(ctx, address)
    }
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        self.ram.read32(ctx, address)
    }
    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        self.ram.write8(ctx, address, value)
    }
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        self.ram.write16(ctx, address, value)
    }
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        self.ram.write32(ctx, address, value)
    }
    fn read_sysreg32(&mut self, _ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        Ok(if address == CPACR_ADDR {
            self.cpacr_reads += 1;
            0x00f0_0000
        } else {
            0
        })
    }
}

#[test]
fn absent_fpu_faults_even_with_full_access() {
    for words in [
        [0xeef1, 0x0a10], // VMRS
        [0xeee1, 0x0a10], // VMSR
        [0xee30, 0x0a00], // VADD.F32
        [0xed91, 0x0a00], // VLDR
        [0xed2d, 0x0b02], // VPUSH
        [0xfe00, 0x0a81], // VSEL
        [0xee00, 0x3a10], // MCR CP10 (VMOV)
        [0xee00, 0x3a18], // MCR CP10 outside the VFP subset
        [0xee10, 0x3a18], // MRC CP10
        [0xec42, 0x1a40], // MCRR CP10
        [0xec54, 0x2b08], // MRRC CP11
        [0xee30, 0x0b00], // CDP CP11 (VADD.F64)
        [0xee00, 0x3010], // MCR CP0
        [0xed81, 0x0404], // STC CP4
    ] {
        let (mut state, ram) = setup::<CortexM3>(&words);
        let mut bus = TestBus {
            ram,
            cpacr_reads: 0,
        };
        let mut cache = DecodeCache::new();
        let mut fused = FusedState::new();
        assert_eq!(
            execute_one(&mut state, &mut bus, &()),
            Err(CpuError::NoCoprocessor),
            "{words:04x?}"
        );
        for _ in 0..2 {
            let outcome = execute_one_cached_classified::<true, _, _, _>(
                &mut state,
                &mut bus,
                &(),
                &mut (),
                &mut cache,
                &mut DirectFetch,
                &mut fused,
            );
            assert_eq!(
                fused.finish(outcome),
                Err(CpuError::NoCoprocessor),
                "{words:04x?}"
            );
        }
        assert_eq!(state.pc(), BASE);
        assert_eq!(bus.cpacr_reads, 0);
    }
}

// Debug and observation consumers must not see FP registers a Cortex-M3 does not have.
#[test]
fn register_view_has_no_fp_registers() {
    use essiun_core::board::Registers;
    let m3 = CpuState::<CortexM3>::default();
    let names: Vec<_> = m3.reg.iter_entries().iter().map(|e| e.name).collect();
    assert!(
        !names
            .iter()
            .any(|n| *n == "fpscr" || (n.starts_with('s') && *n != "sp"))
    );
    assert_eq!(m3.reg.get("s0"), None);
    assert_eq!(m3.reg.get("fpscr"), None);
    let m4 = CpuState::<CortexM4F>::default();
    assert!(m4.reg.get("s0").is_some());
}

#[test]
fn msr_apsr_nzcvqg_ignores_ge() {
    let (mut state, mut bus) = setup::<CortexM3>(&[0xf380, 0x8c00, 0xf3ef, 0x8100]);
    state.r[0] = 0xf80f_0000;
    execute_one(&mut state, &mut bus, &()).unwrap();
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.r[1], 0xf800_0000);
    assert_eq!(state.apsr.ge, 0);
}

#[test]
fn exception_return_ignores_stacked_ge() {
    use essiun_cortex_m::mainline::exception::{
        LazyFpContext, exception_return, push_exception_frame,
    };
    struct NoFp;
    impl LazyFpContext for NoFp {
        fn lspact(&self) -> bool {
            unreachable!()
        }
        fn set_lspact(&mut self, _: bool) {
            unreachable!()
        }
    }
    let (mut state, mut bus) = setup::<CortexM3>(&[]);
    state.set_sp_main(BASE + 0x800);
    push_exception_frame(&mut state, &mut bus, &(), 16, BASE + 1, false, false).unwrap();
    bus.load(state.sp() + 28, &0x090f_0000u32.to_le_bytes());
    let lr = state.lr();
    assert!(exception_return(&mut state, &mut bus, &(), &mut NoFp, lr, false).unwrap());
    assert_eq!(state.apsr.ge, 0);
    assert_eq!(state.xpsr(), 0x0900_0000);
}

#[test]
fn restored_apsr_masks_ge_only_on_m3() {
    use essiun_cortex_m::mainline::state::Apsr;
    let flags = Apsr::<CortexM4F>::from_xpsr_bits(0x080f_0000);
    use essiun_core::state::{StateMeta, decode_state, encode_state};
    let meta = StateMeta {
        id: "apsr",
        schema_version: 1,
        variant: &[],
        firmware_fingerprint: None,
    };
    let saved = encode_state(meta, &flags).unwrap();
    assert_eq!(
        decode_state::<Apsr<CortexM4F>>(&saved, "apsr", 1)
            .unwrap()
            .1,
        flags
    );
    let (_, restored) = decode_state::<Apsr<CortexM3>>(&saved, "apsr", 1).unwrap();
    assert_eq!(restored.ge, 0);
    assert!(restored.q);
}
