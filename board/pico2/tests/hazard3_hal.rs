use mimop::board::{Board, BoardInput, BoardSignals};
use mimop::components::i2c_target::I2cComponent;
use mimop::time::Tick;
use mimop_pico2::Pico2;
use mimop_testkit::toolchain::require_toolchain_or_skip;
use std::{path::PathBuf, process::Command, sync::OnceLock};

fn binary(name: &str) -> Option<Vec<u8>> {
    static BINS: OnceLock<Option<PathBuf>> = OnceLock::new();
    let bins = BINS
        .get_or_init(|| {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let target = "riscv32imac-unknown-none-elf";
            let installed = Command::new("rustc")
                .args(["--print", "target-libdir", "--target", target])
                .output()
                .unwrap();
            if !PathBuf::from(String::from_utf8(installed.stdout).unwrap().trim()).is_dir()
                || !root
                    .join("../../third_party/rp-hal/rp235x-hal/Cargo.toml")
                    .exists()
            {
                require_toolchain_or_skip(
                    "Hazard3 examples require rp-hal and riscv32imac-unknown-none-elf",
                );
                return None;
            }
            let dir = root.join("tests/firmware-rp-hal-riscv");
            let out = std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| dir.join("target"));
            assert!(
                Command::new("cargo")
                    .env("DEFMT_LOG", "info")
                    .current_dir(dir)
                    .args([
                        "build",
                        "--offline",
                        "--locked",
                        "--release",
                        "--bins",
                        "-j3",
                        "--target-dir"
                    ])
                    .arg(&out)
                    .status()
                    .unwrap()
                    .success()
            );
            Some(out.join(target).join("release"))
        })
        .as_ref()?;
    Some(std::fs::read(bins.join(name)).unwrap())
}
fn firmware(name: &str) -> Option<Pico2> {
    let mut board = Pico2::new();
    board.load_elf(&binary(name)?).unwrap();
    Some(board)
}
fn run(b: &mut Pico2, n: u64) {
    b.run_until(Tick(n));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}
fn pins(b: &mut Pico2, n: u64, mask: u64, want: u64) {
    run(b, n);
    let g = b.gpio_output_state();
    assert_eq!(g.output_enable & mask, mask, "{}", b.debug_summary());
    assert_eq!(g.output & mask, want, "{}", b.debug_summary());
}
const LED: u64 = 1 << 25;

#[test]
fn uart() {
    for (name, text) in [
        ("uart", "UART0 says value: 00"),
        ("uart-dma", "DMA UART write"),
        ("uart-loopback", "Testing single byte write/read"),
        ("adc", "Temperature: 876 Pin: 00"),
        ("adc-fifo-dma", "ADC FIFO DMA example"),
        ("adc-fifo-poll", "ADC FIFO poll example"),
        ("powman-test", "Starting AOT"),
        ("rom-funcs", "Partition Table Info @ 0x0\nROM Version: A4"),
    ] {
        let Some(mut b) = firmware(name) else { return };
        run(&mut b, 13_000_000);
        let out = String::from_utf8(b.drain_uart_tx(0)).unwrap();
        assert!(out.contains(text), "{name}: {out}");
        if name == "adc-fifo-dma" {
            assert!((1..1000).contains(&b.soc().dma.read_reg(8)));
        }
    }
}
#[test]
fn usb() {
    let Some(mut b) = firmware("usb") else { return };
    b.usb().unwrap().set_cable(true);
    run(&mut b, 32_000_000);
    assert_eq!(b.usb().unwrap().status(), mimop::usb::Status::Ready);
}
#[test]
fn spi() {
    let Some(mut b) = firmware("spi") else { return };
    run(&mut b, 9_400_000);
    let mut levels = Vec::new();
    for _ in 0..100_000 {
        assert!(b.step_one());
        let g = b.gpio_output_state();
        let cs = g.output & 256 != 0;
        if g.output_enable & 256 != 0 && levels.last() != Some(&cs) {
            levels.push(cs);
        }
    }
    assert!(levels.ends_with(&[false, true, false, true]), "{levels:?}");
    let Some(mut b) = firmware("spi-dma") else {
        return;
    };
    b.soc_mut()
        .periph
        .spi_bus
        .attach(&"spi-echo,sck=GP6,mosi=GP7,miso=GP4".parse().unwrap())
        .unwrap();
    run(&mut b, 9_600_000);
    let end = b.soc().dma.read_reg(0x44);
    assert_eq!(b.soc().bus.sram().read32(end - 4), Some(0x42424242));
}
#[test]
fn i2c() {
    for (name, port, addr) in [
        ("i2c", 1, 0x2c),
        ("i2c-async", 0, 0x76),
        ("i2c-async-cancelled", 0, 0x76),
    ] {
        let Some(mut b) = firmware(name) else { return };
        b.soc_mut()
            .periph
            .i2c_bus
            .port(port)
            .attach(I2cComponent::register_file(addr));
        run(&mut b, 10_000_000);
        let I2cComponent::RegisterFile { regs, .. } =
            &b.soc_mut().periph.i2c_bus.port(port).components()[0]
        else {
            panic!()
        };
        if name.ends_with("cancelled") {
            assert_eq!(regs[30], 31);
            use mimop::{
                defmt_bridge::DefmtDecoder,
                rtt_poller::{RttPoller, RttPollerConfig},
            };
            let rtt = b.rtt_capability().unwrap();
            let mut poller = RttPoller::with_config(RttPollerConfig {
                symbol_addr: None,
                sram_base: rtt.scan_range.sram_base,
                sram_size: rtt.scan_range.sram_size,
            });
            let (bytes, defmt) = poller.poll(rtt.memory).unwrap();
            assert!(defmt);
            assert!(
                DefmtDecoder::from_elf(&binary(name).unwrap())
                    .unwrap()
                    .decode(&bytes)
                    .join("\n")
                    .contains("Timed out.")
            );
        } else {
            assert_eq!(&regs[1..3], &[2, 3], "{name}");
        }
    }
}
#[test]
fn memory_dma() {
    let Some(mut b) = firmware("mem-to-mem-dma") else {
        return;
    };
    pins(&mut b, 9_500_000, LED, LED);
    let end = b.soc().dma.read_reg(4);
    for n in 1..=4 {
        assert_eq!(b.soc().bus.sram().read32(end - 4 * n), Some(0x42424242));
    }
}
#[test]
fn pio() {
    for (name, mask, start, mid, end) in [
        ("pio-blink", LED, 1, 3, 5),
        ("pio-proc-blink", LED, 1, 3, 5),
        ("pio-dma", LED, 1, 3, 5),
        ("pio-side-set", LED, 10, 11, 12),
        ("pio-synchronized", 3, 1, 3, 9),
    ] {
        let Some(mut b) = firmware(name) else { return };
        let initial = if name == "pio-proc-blink" { mask } else { 0 };
        pins(&mut b, start * 1_000_000, mask, initial);
        pins(&mut b, mid * 1_000_000, mask, mask ^ initial);
        pins(
            &mut b,
            if end == 9 { 9_500_000 } else { end * 1_000_000 },
            mask,
            initial,
        );
    }
}
#[test]
fn gpio() {
    for name in [
        "alloc",
        "arch-flip",
        "binary-info-demo",
        "blinky",
        "block-loop",
        "watchdog",
        "gpio-dyn-pin-array",
    ] {
        let Some(mut b) = firmware(name) else { return };
        let mask = if name == "gpio-dyn-pin-array" { 4 } else { LED };
        assert_eq!(b.gpio_output_state().output_enable & mask, 0);
        pins(&mut b, 9_500_000, mask, mask);
    }
}
#[test]
fn input() {
    for (name, pin) in [
        ("gpio-in-out", 23),
        ("gpio-irq-example", 26),
        ("pwm-irq-input", 1),
    ] {
        let Some(mut b) = firmware(name) else { return };
        b.drive_gpio(pin, Some(false)).unwrap();
        run(&mut b, 9_500_000);
        b.drive_gpio(pin, Some(true)).unwrap();
        pins(&mut b, 9_750_000, LED, 0);
        b.drive_gpio(pin, Some(false)).unwrap();
        pins(&mut b, 9_760_000, LED, LED);
    }
}
#[test]
fn pwm() {
    for name in ["pwm-blink", "pwm-blink-embedded-hal-1"] {
        let Some(mut b) = firmware(name) else { return };
        let duty = |b: &Pico2| b.soc().periph.pwm().debug_read(4 * 20 + 12) >> 16;
        run(&mut b, 9_600_000);
        let first = duty(&b);
        run(&mut b, 9_900_000);
        assert!(first > 0 && duty(&b) > first, "{name} {first} {}", duty(&b));
    }
}

#[test]
fn rosc() {
    let Some(mut b) = firmware("rosc-as-system-clock") else {
        return;
    };
    pins(&mut b, 1_000_000, LED, 0);
    pins(&mut b, 30_000_000, LED, LED);
}
