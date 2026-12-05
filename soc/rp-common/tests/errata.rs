use essiun_rp_common::errata::*;

#[test]
fn variants_and_overrides_are_checked() {
    assert!(ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn56).is_err());
    let a2 = ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60).unwrap();
    assert_eq!(a2.chip_revision(), 2);
    assert_eq!(a2.bootrom_version(), 2);
    assert_eq!(
        "A4".parse::<Stepping>().unwrap(),
        Stepping::Rp2350(Rp2350Stepping::A4)
    );
    assert_eq!("qfn80".parse::<Package>().unwrap(), Package::Qfn80);
    assert_eq!(
        "RP2350-E8=off".parse::<ErratumOverride>().unwrap(),
        ErratumOverride {
            id: "RP2350-E8".into(),
            action: Override::ForceOff
        }
    );
}

#[test]
fn errors_are_useful_to_cli_callers() {
    let invalid =
        ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A4), Package::Qfn56).unwrap_err();
    assert_eq!(invalid.to_string(), "package QFN56 is not valid for RP2350");
    let source: &dyn std::error::Error = &invalid;
    assert_eq!(source.to_string(), invalid.to_string());
    assert_eq!(
        ErrataError::UnknownId("RP2350-E99".into()).to_string(),
        "unknown erratum RP2350-E99"
    );
}
