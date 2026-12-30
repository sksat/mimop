use super::*;

#[test]
fn repeated_start_discards_page_and_stop_commits() {
    let mut bus = I2cBus::default();
    bus.port
        .attach(crate::components::i2c_target::I2cComponent::eeprom24(
            80, 256, 8, 1,
        ));
    let mut transfer = |event| bus.exchange(event);
    for event in [
        Start,
        Address(80, false),
        Write(0),
        Write(1),
        Restart,
        Address(80, false),
        Write(0),
        Restart,
        Address(80, true),
    ] {
        assert_eq!(transfer(event), Reply::Ack);
    }
    assert_eq!(transfer(Read), Reply::Byte(255));
    for event in [
        Ack(false),
        Stop,
        Start,
        Address(80, false),
        Write(0),
        Write(42),
        Stop,
        Start,
        Address(80, false),
        Write(0),
        Restart,
        Address(80, true),
    ] {
        transfer(event);
    }
    assert_eq!(transfer(Read), Reply::Byte(42));
    assert_eq!(transfer(Address(81, true)), Reply::Nack);
}

#[test]
fn owner_stretch_and_fraction_survive_split() {
    let mut bus = I2cBus::default();
    bus.claim(Owner::External, 125_000_000, 333_333).unwrap();
    assert!(bus.claim(Owner::Controller(0), 1, 1).is_err());
    let mut now = 0;
    for i in 1..=10000 {
        bus.schedule(now, Write(7));
        now = bus.deadline.unwrap();
        assert_eq!(now, (i * 9 * 125_000_000u64).div_ceil(333_333));
        if i == 42 {
            let bytes = postcard::to_allocvec(&bus).unwrap();
            bus = postcard::from_bytes(&bytes).unwrap();
        }
        assert_eq!(bus.take_due(now - 1), None);
        assert_eq!(bus.take_due(now), Some(Write(7)));
    }
    bus.hold(Read);
    assert_eq!(bus.deadline, None);
    bus.resume(now + 100);
    assert_eq!(
        bus.deadline,
        Some(100 + (10001 * 9 * 125_000_000u64).div_ceil(333_333))
    );
}

#[test]
fn relative_deadline_must_preserve_fractional_credit() {
    let mut bus = I2cBus::default();
    bus.claim(Owner::External, 16_000_000, 333_333).unwrap();
    bus.schedule(0, Start);
    assert!(bus.valid_relative_timing(16_000_000, 333_333));
    bus.deadline = Some(48);
    assert!(!bus.valid_relative_timing(16_000_000, 333_333));
    bus.deadline = Some(u64::MAX);
    assert!(!bus.valid_relative_timing(16_000_000, 333_333));
}
