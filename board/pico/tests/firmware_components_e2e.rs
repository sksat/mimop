//! Firmware + external circuit end-to-end tests.
//!
//! These tests load real firmware ELFs into Pico with external circuits attached,
//! verifying that GPIO signals propagate correctly between firmware and circuit components.

use std::sync::LazyLock;

use mimop::components::gpio::component::ComponentType;
use mimop::components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
use mimop::time::Tick;
use mimop_pico::Pico;

fn led(label: &str) -> ComponentInstance {
    ComponentInstance {
        component_type: ComponentType::Led,
        label: label.to_string(),
    }
}

fn button(label: &str) -> ComponentInstance {
    ComponentInstance {
        component_type: ComponentType::PushButton,
        label: label.to_string(),
    }
}

fn conn(gpio: u8, component_index: usize, port: &str) -> Connection {
    Connection {
        gpio,
        component_index,
        port: port.to_string(),
    }
}

fn build_firmware_asm(name: &str) -> Option<Vec<u8>> {
    mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
}

fn build_firmware_rs(bin_name: &str) -> Option<Vec<u8>> {
    mimop_testkit::firmware::build_rs(env!("CARGO_MANIFEST_DIR"), bin_name)
}

// Cached to avoid parallel build races.
static BLINK_SIMPLE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| build_firmware_asm("blink_simple"));

/// blink_simple firmware drives GPIO25 high → external LED on GPIO25 should turn on.
#[test]
fn blink_firmware_lights_external_led_on_gpio25() {
    let elf_data = match BLINK_SIMPLE_ELF.as_ref() {
        Some(d) => d,
        None => {
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi toolchain not available",
            );
            return;
        }
    };

    let mut sys = Pico::new();

    let graph = GpioWiring {
        components: vec![led("ExtLED25")],
        connections: vec![conn(25, 0, "anode")],
    };
    sys.load_components(&graph).unwrap();

    // LED should be off before firmware runs
    assert_eq!(sys.components().unwrap().led_on(0), Ok(false));

    sys.soc_mut().load_elf(elf_data).unwrap();
    sys.run_until(Tick(500));

    // Firmware drives GPIO25 high → external LED should be on
    assert!(
        !sys.is_halted(),
        "blink_simple should not halt: {:?}",
        sys.soc().halt_reason()
    );
    assert_eq!(
        sys.components().unwrap().led_on(0),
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
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };

    let mut sys = Pico::new();

    let graph = GpioWiring {
        components: vec![led("LED_GP0"), led("LED_GP2"), led("LED_GP25")],
        connections: vec![
            conn(0, 0, "anode"),
            conn(2, 1, "anode"),
            conn(25, 2, "anode"),
        ],
    };
    sys.load_components(&graph).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(1000));

    assert!(
        !sys.is_halted(),
        "multi_gpio should not halt: {:?}",
        sys.soc().halt_reason()
    );

    let circuit = sys.components().unwrap();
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
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };

    let mut sys = Pico::new();

    let graph = GpioWiring {
        components: vec![button("BTN_GP0")],
        connections: vec![conn(0, 0, "out")],
    };
    sys.load_components(&graph).unwrap();

    sys.press_button(0).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(1_000_000));

    assert!(
        !sys.is_halted(),
        "gpio_uart_status should not halt: {:?}",
        sys.soc().halt_reason()
    );

    // Firmware reads GPIO[3:0] = 0001 (button pressed on GPIO0)
    let tx_data = sys.soc_mut().periph.uart0.drain_tx();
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
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };

    let mut sys = Pico::new();

    // Attach button on GPIO0 but do NOT press
    let graph = GpioWiring {
        components: vec![button("BTN_GP0")],
        connections: vec![conn(0, 0, "out")],
    };
    sys.load_components(&graph).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(1_000_000));

    assert!(
        !sys.is_halted(),
        "gpio_uart_status should not halt: {:?}",
        sys.soc().halt_reason()
    );

    let tx_data = sys.soc_mut().periph.uart0.drain_tx();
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
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "missing thumbv6m-none-eabi rust-std for firmware-rs",
            );
            return;
        }
    };

    let mut sys = Pico::new();

    let graph = GpioWiring {
        components: vec![button("BTN"), led("ExtLED")],
        connections: vec![conn(0, 0, "out"), conn(25, 1, "anode")],
    };
    sys.load_components(&graph).unwrap();

    sys.press_button(0).unwrap();

    sys.soc_mut().load_elf(&elf_data).unwrap();
    sys.run_until(Tick(1_000_000));

    assert!(!sys.is_halted());

    // Button press → firmware reads GPIO0=1 → sets LED (GPIO25)
    let tx_data = sys.soc_mut().periph.uart0.drain_tx();
    let output = String::from_utf8_lossy(&tx_data);
    assert!(output.contains("GPIO[3:0]=0001"));

    // Both onboard LED and external LED on GPIO25 should be on
    assert!(sys.led_on(), "onboard LED should be on");
    assert_eq!(
        sys.components().unwrap().led_on(1),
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
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "arm-none-eabi toolchain not available",
            );
            return;
        }
    };

    let mut sys = Pico::new();

    // Attach LED on GPIO15 (not used by blink_simple firmware)
    let graph = GpioWiring {
        components: vec![led("UnusedLED")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_components(&graph).unwrap();

    sys.soc_mut().load_elf(elf_data).unwrap();
    sys.run_until(Tick(500));

    assert!(!sys.is_halted());
    // LED on GPIO15 should stay off (firmware only touches GPIO25)
    assert_eq!(
        sys.components().unwrap().led_on(0),
        Ok(false),
        "LED on unused GPIO15 should remain off"
    );
}

// pico-examples pio/ws2812 GRB ordering and pico_status_led's 50 us latch.
#[test]
fn strip_scenario_resumes_mid_frame() {
    use mimop::{
        board_io::BoardSignals,
        components::component::attach_components,
        debug::DebugTarget,
        scenario::{run, rust_api::ticks},
        state::SaveState,
    };
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "ws2812_strip")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ws2812_strip");
        return;
    };
    let mut pico = Pico::new();
    pico.load_elf(&elf).unwrap();
    attach_components(
        &mut pico,
        &["ws2812,pin=GP16,width=4,height=2".parse().unwrap()],
    )
    .unwrap();
    pico.run_until(Tick(2000));
    let saved = pico.save_state().unwrap();
    pico.run_until(Tick(45000));
    pico.restore_state(&saved).unwrap();
    let result = run(&mut pico, Default::default(), |s| async move {
        assert_eq!(s.pixel(1), Some([0; 3]));
        s.sleep(ticks(43_000)).await?;
        assert_eq!(s.pixel(1), Some([36, 108, 219]));
        assert_eq!(s.pixel(8), None);
        Ok(())
    });
    assert!(result.failure.is_none(), "{:?}", result.failure);
    // The LEDs keep their colours over a reset that restarts the clock, and receive the next frame.
    let pixel = |pico: &Pico| pico.strip_frame().unwrap().rgb888[3..6].to_vec();
    let generation = |pico: &Pico| pico.strip_frame().unwrap().frame_counter;
    let before = generation(&pico);
    pico.soc_mut().reset();
    assert_eq!(pixel(&pico), [36, 108, 219]);
    pico.run_until(Tick(45_000));
    assert_eq!(pixel(&pico), [36, 108, 219]);
    assert!(generation(&pico) > before);
}

// docs/connecting.md: one chain in addition to eight controls.
#[test]
fn strip_is_not_a_control() {
    use mimop::components::component::attach_components;
    let mut specs: Vec<_> = (0..8).map(|i| format!("led,pin=GP{i},name=L{i}")).collect();
    specs.push("ws2812,pin=GP16".into());
    let parse = |specs: &[String]| specs.iter().map(|s| s.parse().unwrap()).collect::<Vec<_>>();
    attach_components(&mut Pico::new(), &parse(&specs)).unwrap();
    specs.push("led,pin=GP8,name=L8".into());
    assert!(attach_components(&mut Pico::new(), &parse(&specs)).is_err());
}

// ST7789V §§9.1.20–22: row 52 is hidden, row 53 starts the panel.
#[test]
fn spi_display_offset() {
    use mimop::{board_io::BoardSignals, components::component::attach_components};
    let Some(elf) = build_firmware_asm("st7789_offset") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("st7789_offset");
        return;
    };
    let mut pico = Pico::new();
    pico.load_elf(&elf).unwrap();
    attach_components(
        &mut pico,
        &[
            "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21,height=135,y_offset=53"
                .parse()
                .unwrap(),
        ],
    )
    .unwrap();
    pico.run_until(Tick(50_000));
    let frame = pico.framebuffer().unwrap();
    assert!(frame.display_on && frame.backlight);
    assert_eq!(&frame.rgb888[..6], &[0, 255, 0, 0, 0, 0]);
    pico.run_until(Tick(4_000_000));
    let rgb = pico.framebuffer().unwrap().rgb888;
    assert_eq!(&rgb[720..723], &[255, 0, 0]);
    assert_eq!(&rgb[rgb.len() - 3..], &[0, 0, 255]);
}
