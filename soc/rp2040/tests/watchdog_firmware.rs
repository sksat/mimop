use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;

fn run_firmware(elf: &[u8], batched: bool) -> (Vec<u8>, u64, u32, u32, u64) {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).unwrap();
    let mut transcript = Vec::new();
    let mut deadline = None;
    let mut armed_at = None;
    let mut timeout_tick = None;
    while sys.current_tick.0 < 1_200_000 {
        if batched {
            let next = (sys.current_tick.0 + 100).min(1_200_000);
            sys.run_until(Tick(next));
        } else {
            sys.step_one();
        }
        transcript.extend(sys.periph.uart0.drain_tx());
        let now = sys.current_tick.0;
        if deadline.is_none() && sys.periph.watchdog.deadline() != u64::MAX {
            deadline = Some(sys.periph.watchdog.deadline());
            armed_at = Some(now);
        }
        if timeout_tick.is_none() && sys.periph.watchdog.read(8, now) & 1 != 0 {
            timeout_tick = Some(now);
        }
    }
    if !batched {
        assert_eq!(
            deadline,
            armed_at.map(|start| ((start - 1) / 125 + 200) * 125)
        );
    }
    if batched {
        assert!(timeout_tick.unwrap() > deadline.unwrap());
        assert!(timeout_tick.unwrap() <= deadline.unwrap() + 100);
    } else {
        assert_eq!(timeout_tick, deadline.map(|d| d + 1));
    }
    (
        transcript,
        sys.current_tick.0,
        sys.periph.watchdog.read(8, sys.current_tick.0),
        sys.periph.watchdog.read(0x0c, sys.current_tick.0),
        deadline.unwrap(),
    )
}

#[test]
fn watchdog_reboot_firmware_matches_step_and_batch() {
    let Some(elf) =
        essiun_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "watchdog_reboot")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi-gcc not available");
        return;
    };
    let stepped = run_firmware(&elf, false);
    let batched = run_firmware(&elf, true);
    assert_eq!(stepped, batched);
    assert_eq!(
        stepped.0,
        b"Clean boot\nRebooted by Watchdog! n=1\nScratch boot\n"
    );
    assert_eq!(stepped.1, 1_200_000);
    assert_eq!(stepped.2 & 2, 2);
    assert_eq!(stepped.3, 2);
}
