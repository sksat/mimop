use mimop::errata::*;
static REGISTRY: ErrataRegistry = ErrataRegistry {
    mcu: "TEST",
    revisions: &["A"],
    packages: &["DIP"],
    default: ChipVariant {
        mcu: "TEST",
        revision: "A",
        package: "DIP",
    },
    table: &[],
};
#[test]
fn names_are_canonical_and_checked() {
    let v = REGISTRY.variant("a", "dip").unwrap();
    assert_eq!(v, REGISTRY.default);
    let set = REGISTRY.resolve(&ErrataConfig::new(v)).unwrap();
    assert!(
        REGISTRY
            .decode(&postcard::to_allocvec(&(v, 1u64)).unwrap())
            .is_err()
    );
    assert!(REGISTRY.variant("b", "dip").is_err());
    assert!(REGISTRY.variant("a", "qfn").is_err());
    assert_eq!(
        REGISTRY
            .decode(&postcard::to_allocvec(&(v, set)).unwrap())
            .unwrap(),
        (v, set)
    );
    assert!(
        REGISTRY
            .decode(&postcard::to_allocvec(&("OTHER", "A", "DIP", set)).unwrap())
            .is_err()
    );
    assert_eq!(
        "TEST-E8=off".parse::<ErratumOverride>().unwrap(),
        ErratumOverride {
            id: "TEST-E8".into(),
            action: Override::ForceOff
        }
    );
}
