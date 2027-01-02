use super::*;
fn profile<P: CortexMProfile>(count: usize, size: usize) {
    let doc = roxmltree::Document::parse_with_options(
        P::xml(),
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap();
    let regs: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("reg"))
        .collect();
    assert_eq!(regs.len(), count);
    let mut offset = 0;
    for (i, r) in regs.iter().enumerate() {
        assert_eq!(r.attribute("regnum").unwrap().parse::<usize>().unwrap(), i);
        let Some(gdbstub::arch::lldb::RegisterInfo::Register(info)) = P::lldb_register_info(i)
        else {
            panic!("missing LLDB register {i}")
        };
        assert_eq!(info.name, r.attribute("name").unwrap());
        assert_eq!(info.offset, offset);
        offset += info.bitsize / 8;
        let (id, n) = CortexMRegId::<P>::from_raw_id(i).unwrap();
        assert_eq!(id.to_raw_id(), Some(i));
        assert_eq!(
            n.unwrap().get() * 8,
            r.attribute("bitsize").unwrap().parse::<usize>().unwrap()
        );
    }
    assert_eq!(offset, size);
    assert!(CortexMRegId::<P>::from_raw_id(count).is_none());
    let bytes: Vec<_> = (0..size).map(|i| i as u8).collect();
    let mut file = CortexMRegs::<P>::default();
    file.gdb_deserialize(&bytes).unwrap();
    let mut out = vec![];
    file.gdb_serialize(|b| out.push(b.unwrap()));
    assert_eq!(out, bytes);
    assert!(file.gdb_deserialize(&bytes[1..]).is_err());
}
#[test]
fn layouts() {
    profile::<ArmV6M>(21, 84);
    profile::<ArmV7M>(23, 92);
    profile::<ArmV7EMFpu>(40, 224);
    profile::<ArmV8MFpu>(56, 288);
    let mut file = CortexMRegs::<ArmV7EMFpu>::default();
    file.s[0] = 0x12345678;
    file.s[1] = 0xabcdef01;
    let mut wire = vec![];
    file.gdb_serialize(|b| wire.push(b.unwrap()));
    assert_eq!(&wire[92..100], &0xabcdef0112345678u64.to_le_bytes());
    let d = ArmV7EMFpu::layout()[23];
    assert_eq!(
        d.words().collect::<Vec<_>>(),
        [arm_reg::S0, arm_reg::S0 + 1]
    );
}

#[test]
fn target_description_xml_is_valid() {
    let xml = ArmCortexM0Plus::target_description_xml();
    assert!(xml.is_some());
    let xml = xml.unwrap();
    assert!(xml.contains("org.gnu.gdb.arm.m-profile"));
    assert!(xml.contains("org.gnu.gdb.arm.m-system"));
    assert!(xml.contains(r#"name="pc""#));
    assert!(xml.contains(r#"name="xpsr""#));
    assert!(xml.contains(r#"name="msp""#));
    assert!(xml.contains(r#"name="control""#));
    // Should NOT contain basepri/faultmask (ARMv7-M only)
    assert!(!xml.contains("basepri"));
    assert!(!xml.contains("faultmask"));
}

#[test]
fn register_serialize_roundtrip() {
    let mut regs = CortexMRegs::<ArmV6M>::default();
    regs.r[0] = 0xDEADBEEF;
    regs.pc = 0x20000100;
    regs.sp = 0x20042000;
    regs.xpsr = 0x61000000;
    regs.msp = 0x20042000;
    regs.primask = 1;
    regs.control = 0x02;

    // Serialize
    let mut bytes = Vec::new();
    regs.gdb_serialize(|b| bytes.push(b.unwrap()));
    assert_eq!(bytes.len(), 21 * 4);

    // Deserialize
    let mut regs2 = CortexMRegs::<ArmV6M>::default();
    regs2.gdb_deserialize(&bytes).unwrap();
    assert_eq!(regs, regs2);
}

#[test]
fn reg_id_roundtrip() {
    // Test all valid register IDs
    for id in 0..=20 {
        let (reg, size) = CortexMRegId::<ArmV6M>::from_raw_id(id).unwrap();
        assert_eq!(size, NonZeroUsize::new(4));
        assert_eq!(reg.to_raw_id(), Some(id));
    }
    // Invalid register ID
    assert!(CortexMRegId::<ArmV6M>::from_raw_id(21).is_none());
    assert!(CortexMRegId::<ArmV6M>::from_raw_id(100).is_none());
}

#[test]
fn gdb_reg_mapping() {
    // Core regs: same numbering
    for i in 0..=16 {
        assert_eq!(gdb_reg_to_debug_reg(i), Some(i as u16));
    }
    // System regs
    assert_eq!(gdb_reg_to_debug_reg(17), Some(17)); // msp
    assert_eq!(gdb_reg_to_debug_reg(18), Some(18)); // psp
    assert_eq!(gdb_reg_to_debug_reg(19), Some(19)); // primask
    assert_eq!(gdb_reg_to_debug_reg(20), Some(22)); // control → 22
    // Invalid
    assert_eq!(gdb_reg_to_debug_reg(21), None);
}

#[test]
fn stop_reason_signals() {
    use mimop::debug::StopReason;
    assert_eq!(
        stop_reason_to_signal(&StopReason::HaltRequest),
        signals::SIGINT
    );
    assert_eq!(
        stop_reason_to_signal(&StopReason::Breakpoint(0x1000)),
        signals::SIGTRAP
    );
    assert_eq!(
        stop_reason_to_signal(&StopReason::SingleStep),
        signals::SIGTRAP
    );
    assert_eq!(
        stop_reason_to_signal(&StopReason::Error("test".into())),
        signals::SIGILL
    );
}

#[test]
fn breakpoint_kind_thumb() {
    assert!(CortexMBreakpointKind::from_usize(2).is_some());
    assert!(CortexMBreakpointKind::from_usize(0).is_some());
    // kind=4 accepted for LLDB compatibility (sends 4-byte kind for Thumb targets)
    assert!(CortexMBreakpointKind::from_usize(4).is_some());
    assert!(CortexMBreakpointKind::from_usize(3).is_none());
}

#[test]
fn hardware_profiles_select_register_layouts() {
    use mimop_cortex_m::debug as cpu;
    assert_eq!(cpu::ArmV6M::layout().len(), 21);
    assert_eq!(cpu::ArmV7M::layout().len(), 23);
    assert_eq!(cpu::ArmV7EMFpu::layout().len(), 40);
}
