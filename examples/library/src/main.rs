use mimop::{Emulator, scenario::uart};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut emu = Emulator::new(mimop_pico::Pico::new)?;
    emu.load_firmware(&std::fs::read("s1.elf")?)?;
    emu.run(|s| async move {
        s.wait(uart(0).line("ready"))
            .within(Duration::from_millis(10))
            .await?;
        s.gpio(2)?.set(true)?;
        s.wait(uart(0).line("pressed"))
            .within(Duration::from_millis(10))
            .await?;
        Ok(())
    })?;
    assert!(emu.led_on().unwrap());
    Ok(())
}
