#[test]
fn misaligned_region_obeys_op_limits() {
    use essiun_core::board::OpLimitPolicy;
    let kind = "MPU region base not aligned to SIZE";
    for policy in [OpLimitPolicy::Warn, OpLimitPolicy::Strict] {
        let mut s = program(&[0x6801, 0xbf00]);
        s.set_op_limit_policy(policy);
        s.cpu_mut().r[0] = RAM;
        s.cpu_write32(RAM, 42).unwrap();
        region(&mut s, 0, RAM, 0x17);
        region(&mut s, 5, RAM + 0x800, 0x03000017);
        s.cpu_write32(CTRL, 5).unwrap();
        if policy == OpLimitPolicy::Strict {
            assert!(!s.step_one());
            let reason = s.halt_reason().unwrap();
            assert!(
                reason.starts_with(&format!("unsupported: {kind} at PC ")),
                "{reason}"
            );
            assert!(reason.ends_with("(run with --op-limits warn to continue)"));
        } else {
            assert!(s.step_one(), "{:?}", s.halt_reason());
            assert_eq!(s.cpu().r[1], 42);
            s.cpu_write32(CTRL, 5).unwrap();
            assert!(s.step_one());
            let warnings = s.op_limit_warnings();
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains(&format!(
                "{kind} (region 5 base {:#010x}, SIZE 4096 B)",
                RAM + 0x800
            )));
        }
    }
}

#[test]
fn rasr_alias_halfword_commits_alignment_check() {
    let mut s = program(&[0x8001]);
    region(&mut s, 5, RAM + 0x800, 0x03000015);
    s.cpu_write32(CTRL, 5).unwrap();
    s.cpu_mut().r[0] = 0xe000_eda8;
    s.cpu_mut().r[1] = 0x17;
    assert!(s.step_one(), "{:?}", s.halt_reason());
    let warnings = s.op_limit_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("MPU region base not aligned to SIZE"));
}
