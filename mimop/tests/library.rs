use mimop::{Emulator, RunError, Signal, Tick, scenario::gpio};
use std::{cell::Cell, rc::Rc, time::Duration};

#[test]
fn factory_load_restore_and_shared_clock() -> Result<(), Box<dyn std::error::Error>> {
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let mut emu = Emulator::try_new(move || {
        count.set(count.get() + 1);
        Ok(mimop_pico::Pico::new())
    })?;
    assert!(emu.load_firmware(b"bad").is_err());
    let saved = emu.save_state()?;
    assert_eq!(emu.board_name(), "pico");
    assert_eq!(emu.state_id(), "rp-pico");
    assert_eq!(mimop::state::peek_state_header(&saved)?.id, emu.state_id());
    emu.restore_state(&saved)?;
    assert_eq!(calls.get(), 3);
    assert!(emu.drive_gpio(90, Some(true)).is_err());
    Ok(())
}

#[test]
fn batch_and_scenario_resume() -> Result<(), Box<dyn std::error::Error>> {
    let Some(elf) = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "blink_simple")
    else {
        return Ok(());
    };
    let mut emu = Emulator::new(mimop_pico::Pico::new)?;
    emu.load_firmware(&elf)?;
    emu.run_for(Duration::from_nanos(1))?;
    assert!(emu.current_tick() > Tick(0));
    emu.run_until(Tick(100))?;
    emu.drive_gpio(2, Some(false))?;
    for level in [true, false] {
        let report = emu.run(move |s| async move {
            s.gpio(2)?.set(level)?;
            Ok(())
        })?;
        assert_eq!(report.inputs.len(), 1);
        assert_eq!(report.inputs[0].index, 0);
    }
    let start = emu.current_tick();
    let error = emu
        .run(|s| async move {
            s.wait(gpio(2).rise())
                .within(mimop::scenario::rust_api::ticks(5))
                .await?;
            Ok(())
        })
        .unwrap_err();
    assert!(
        matches!(error,RunError::Timeout {deadline, tick, ..} if deadline.0==start.0+5 && tick>deadline)
    );
    emu.record_vcd(std::io::sink(), &[Signal::Pad(25)])?;
    emu.run_for(Duration::from_micros(1))?;
    assert!(emu.current_tick() > Tick(200));
    Ok(())
}

#[test]
fn sources_survive_host_boundaries() {
    use std::{error::Error, io};
    let text = include_str!("../../examples/press/mimop.toml");
    let e = mimop::project::parse(text, |_, _| {
        Err::<(), _>(io::Error::from(io::ErrorKind::NotFound))
    })
    .unwrap_err();
    assert!(e.source().unwrap().is::<io::Error>());
    struct Broken;
    impl io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut emu = Emulator::new(mimop_pico::Pico::new).unwrap();
    let e = emu.record_vcd(Broken, &[Signal::Pad(25)]).unwrap_err();
    assert!(e.source().unwrap().is::<io::Error>());
}

#[test]
fn load_project_and_press_control() -> Result<(), Box<dyn std::error::Error>> {
    let Some(elf) = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "blink_simple")
    else {
        return Ok(());
    };
    let dir = mimop_testkit::scratch::ScratchDir::new("rust-project");
    std::fs::write(dir.join("press.elf"), elf)?;
    std::fs::write(dir.join("press.ts"), "")?;
    let path = dir.join("mimop.toml");
    std::fs::write(&path, include_str!("../../examples/press/mimop.toml"))?;
    let mut registry = mimop::BoardRegistry::new();
    assert!(
        matches!(Emulator::from_project(&path,&registry),Err(mimop::ProjectError::Build(mimop::BuildError::UnknownBoard(id))) if id=="pico")
    );
    registry.register("pico", mimop_pico::Pico::new);
    let mut emu = Emulator::from_project(path, &registry)?;
    assert_eq!(emu.components().len(), 1);
    let held_low = |drive: mimop::board_io::GpioDrive| drive.drive & !drive.level & 4 != 0;
    emu.set_button("Press", true)?;
    assert!(held_low(emu.gpio_drive()));
    let snapshot = emu.save_state()?;
    let mut other = Emulator::new(mimop_pico::Pico::new)?;
    other.restore_state(&snapshot)?;
    assert_eq!(other.components(), emu.components());
    assert_eq!(other.save_state()?, snapshot);
    other.set_button("Press", false)?;
    assert!(!held_low(other.gpio_drive()));
    Ok(())
}
