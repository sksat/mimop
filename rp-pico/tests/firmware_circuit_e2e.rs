//! Firmware + external circuit end-to-end tests.
//!
//! These tests load real firmware ELFs into PicoSystem with external circuits attached,
//! verifying that GPIO signals propagate correctly between firmware and circuit devices.

use std::sync::LazyLock;

use essiun_circuit::device::DeviceType;
use essiun_circuit::graph::{CircuitGraph, Connection, DeviceInstance};
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;

// --- Helpers ---

fn led(label: &str) -> DeviceInstance {
    DeviceInstance {
        device_type: DeviceType::Led,
        label: label.to_string(),
    }
}

fn button(label: &str) -> DeviceInstance {
    DeviceInstance {
        device_type: DeviceType::PushButton,
        label: label.to_string(),
    }
}

fn conn(gpio: u8, device_index: usize, port: &str) -> Connection {
    Connection {
        gpio,
        device_index,
        port: port.to_string(),
    }
}

// --- Firmware build helpers ---

fn build_firmware_asm(name: &str) -> Option<Vec<u8>> {
    use std::process::Command;

    // firmware source lives in rp2040/tests/firmware/ relative to workspace root
    let pico_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let firmware_dir = pico_dir.parent().unwrap().join("rp2040/tests/firmware");
    let src = firmware_dir.join(format!("{}.s", name));
    let ld_script = firmware_dir.join("minimal.ld");

    // Use a private temp dir to avoid racing with rp2040/tests/e2e.rs builds
    let tmp = std::env::temp_dir().join(format!("essiun-rp-pico-fw-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).ok()?;
    let obj = tmp.join(format!("{}.o", name));
    let elf = tmp.join(format!("{}.elf", name));

    if Command::new("arm-none-eabi-as")
        .arg("--version")
        .output()
        .is_err()
    {
        return None;
    }

    let as_status = Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m0plus", "-mthumb"])
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .status()
        .ok()?;
    if !as_status.success() {
        return None;
    }

    let ld_status = Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(&ld_script)
        .arg(&obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?;
    if !ld_status.success() {
        return None;
    }

    std::fs::read(&elf).ok()
}

fn build_firmware_rs(bin_name: &str) -> Option<Vec<u8>> {
    use std::process::Command;

    let pico_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let firmware_dir = pico_dir.parent().unwrap().join("rp2040/tests/firmware-rs");
    let output = Command::new("cargo")
        .args(["build", "--release", "--bin", bin_name])
        .env_remove("CARGO_TARGET_DIR")
        .current_dir(&firmware_dir)
        .output()
        .ok()?;
    if !output.status.success() {
        eprintln!(
            "firmware-rs build failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return None;
    }

    let elf_path = firmware_dir.join(format!("target/thumbv6m-none-eabi/release/{}", bin_name));
    std::fs::read(&elf_path).ok()
}

// --- Cached firmware builds (avoid parallel build races) ---

static BLINK_SIMPLE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| build_firmware_asm("blink_simple"));

// === Tests ===

/// blink_simple firmware drives GPIO25 high → external LED on GPIO25 should turn on.
#[test]
fn blink_firmware_lights_external_led_on_gpio25() {
    let elf_data = match BLINK_SIMPLE_ELF.as_ref() {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
    };

    let mut sys = PicoSystem::new();

    // Attach external LED on GPIO25
    let graph = CircuitGraph {
        devices: vec![led("ExtLED25")],
        connections: vec![conn(25, 0, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    // LED should be off before firmware runs
    assert_eq!(sys.circuit().unwrap().led_on(0), Ok(false));

    // Load and run firmware
    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(500));

    // Firmware drives GPIO25 high → external LED should be on
    assert!(
        !sys.is_halted(),
        "blink_simple should not halt: {:?}",
        sys.soc().halt_reason()
    );
    assert_eq!(
        sys.circuit().unwrap().led_on(0),
        Ok(true),
        "external LED on GPIO25 should be on after blink firmware"
    );
    // Board LED should also be on (GPIO25 is the Pico onboard LED)
    assert!(sys.led_on(), "onboard LED should also be on");
}

/// multi_gpio firmware: final state GPIO0=0, GPIO1=0, GPIO2=1, GPIO25=1.
/// Attach LEDs on GPIO0, GPIO2, and GPIO25 and verify states.
#[test]
fn multi_gpio_firmware_with_multiple_leds() {
    let elf_data = match build_firmware_rs("multi_gpio") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };

    let mut sys = PicoSystem::new();

    // Attach LEDs on GPIO0, GPIO2, GPIO25
    let graph = CircuitGraph {
        devices: vec![led("LED_GP0"), led("LED_GP2"), led("LED_GP25")],
        connections: vec![
            conn(0, 0, "anode"),
            conn(2, 1, "anode"),
            conn(25, 2, "anode"),
        ],
    };
    sys.load_circuit(&graph).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(1000));

    assert!(
        !sys.is_halted(),
        "multi_gpio should not halt: {:?}",
        sys.soc().halt_reason()
    );

    let circuit = sys.circuit().unwrap();
    // GPIO0 = 0 (set then cleared) → LED off
    assert_eq!(
        circuit.led_on(0),
        Ok(false),
        "LED on GPIO0 should be off (cleared)"
    );
    // GPIO2 = 1 (XOR toggled) → LED on
    assert_eq!(
        circuit.led_on(1),
        Ok(true),
        "LED on GPIO2 should be on (XOR toggled)"
    );
    // GPIO25 = 1 → LED on
    assert_eq!(circuit.led_on(2), Ok(true), "LED on GPIO25 should be on");
}

/// gpio_uart_status firmware reads GPIO[3:0] input and reports via UART.
/// Attach a button on GPIO0, press it, and verify firmware reads high.
#[test]
fn button_press_visible_to_firmware_via_uart() {
    let elf_data = match build_firmware_rs("gpio_uart_status") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };

    let mut sys = PicoSystem::new();

    // Attach button on GPIO0
    let graph = CircuitGraph {
        devices: vec![button("BTN_GP0")],
        connections: vec![conn(0, 0, "out")],
    };
    sys.load_circuit(&graph).unwrap();

    // Press button before running firmware
    sys.press_button(0).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(2000));

    assert!(
        !sys.is_halted(),
        "gpio_uart_status should not halt: {:?}",
        sys.soc().halt_reason()
    );

    // Firmware reads GPIO[3:0] = 0001 (button pressed on GPIO0)
    let tx_data = sys.soc_mut().uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(
        output.contains("GPIO[3:0]=0001"),
        "firmware should see GPIO0=1 from button press, got: {:?}",
        output
    );
    // LED should be on (firmware sets LED when GPIO0=1)
    assert!(sys.led_on(), "LED should be on when GPIO0=1");
}

/// gpio_uart_status firmware with button NOT pressed → GPIO0=0.
#[test]
fn button_not_pressed_firmware_sees_zero() {
    let elf_data = match build_firmware_rs("gpio_uart_status") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };

    let mut sys = PicoSystem::new();

    // Attach button on GPIO0 but do NOT press
    let graph = CircuitGraph {
        devices: vec![button("BTN_GP0")],
        connections: vec![conn(0, 0, "out")],
    };
    sys.load_circuit(&graph).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(2000));

    assert!(
        !sys.is_halted(),
        "gpio_uart_status should not halt: {:?}",
        sys.soc().halt_reason()
    );

    let tx_data = sys.soc_mut().uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(
        output.contains("GPIO[3:0]=0000"),
        "firmware should see GPIO0=0 with button released, got: {:?}",
        output
    );
    // LED should be off (firmware only sets LED when GPIO0=1)
    assert!(!sys.led_on(), "LED should be off when GPIO0=0");
}

/// Combined: button on GPIO0 + LED on GPIO25. Firmware reads button and drives LED.
#[test]
fn button_and_led_circuit_with_firmware() {
    let elf_data = match build_firmware_rs("gpio_uart_status") {
        Some(d) => d,
        None => {
            eprintln!("skipping: firmware-rs build failed");
            return;
        }
    };

    let mut sys = PicoSystem::new();

    // Attach both button (GPIO0) and external LED (GPIO25)
    let graph = CircuitGraph {
        devices: vec![button("BTN"), led("ExtLED")],
        connections: vec![conn(0, 0, "out"), conn(25, 1, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    // Press button
    sys.press_button(0).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(2000));

    assert!(!sys.is_halted());

    // Button press → firmware reads GPIO0=1 → sets LED (GPIO25)
    let tx_data = sys.soc_mut().uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(output.contains("GPIO[3:0]=0001"));

    // Both onboard LED and external LED on GPIO25 should be on
    assert!(sys.led_on(), "onboard LED should be on");
    assert_eq!(
        sys.circuit().unwrap().led_on(1),
        Ok(true),
        "external LED on GPIO25 should be on"
    );
}

/// Circuit with no firmware interaction: external LED on unused GPIO stays off.
#[test]
fn led_on_unused_gpio_stays_off() {
    let elf_data = match BLINK_SIMPLE_ELF.as_ref() {
        Some(d) => d,
        None => {
            eprintln!("skipping: arm-none-eabi toolchain not available");
            return;
        }
    };

    let mut sys = PicoSystem::new();

    // Attach LED on GPIO15 (not used by blink_simple firmware)
    let graph = CircuitGraph {
        devices: vec![led("UnusedLED")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(500));

    assert!(!sys.is_halted());
    // LED on GPIO15 should stay off (firmware only touches GPIO25)
    assert_eq!(
        sys.circuit().unwrap().led_on(0),
        Ok(false),
        "LED on unused GPIO15 should remain off"
    );
}
