use mimop::time::Tick;
use mimop_stm32h743::{Part, system::Stm32h743System};

/// ST's HAL sets the time, wakes from Stop by an alarm and finds the backup registers after a reset.
#[test]
fn cube_rtc() {
    let Some(elf) = mimop_testkit::firmware::build_h743_cube_rtc(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    for part in [Part::H743, Part::H753] {
        let mut s = Stm32h743System::with_part(part, None);
        s.load_elf(&elf).unwrap();
        s.run_until(Tick(65_000_000));
        assert_eq!(s.halt_reason(), None);
        assert_eq!(s.cpu_read32(0x5800_4050), Ok(0x743));
        assert_eq!(s.cpu_read32(0x5800_4054), Ok(0x12_0001));
    }
}
