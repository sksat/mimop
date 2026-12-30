//! External circuit integration tests for PicoSystem.

use mimop_components::gpio::component::ComponentType;
use mimop_components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
use mimop_components::gpio::runtime::ComponentState;
use mimop_pico::{PicoComponentError, PicoSystem};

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

fn led_button_graph() -> GpioWiring {
    GpioWiring {
        components: vec![led("LED1"), button("BTN1")],
        connections: vec![conn(15, 0, "anode"), conn(10, 1, "out")],
    }
}

#[test]
fn load_circuit_succeeds() {
    let mut sys = PicoSystem::new();
    assert!(sys.components().is_none());
    sys.load_components(&led_button_graph()).unwrap();
    assert!(sys.components().is_some());
}

#[test]
fn load_circuit_initial_led_sync() {
    let mut sys = PicoSystem::new();
    let graph = led_button_graph();
    sys.load_components(&graph).unwrap();
    // GPIO15 not driven by SoC → LED should be off
    let circuit = sys.components().unwrap();
    assert_eq!(circuit.led_on(0), Ok(false));
}

#[test]
fn load_circuit_syncs_led_to_current_gpio_output() {
    let mut sys = PicoSystem::new();

    // Drive GPIO15 high BEFORE loading circuit
    sys.soc_mut().write_io_bank0(0x40014000 + 15 * 8 + 4, 5); // FUNCSEL = SIO
    sys.soc_mut().write_sio(0x020, 1 << 15);
    sys.soc_mut().write_sio(0x010, 1 << 15);
    sys.step_one(); // resolve GPIO so pin_levels() reflects output

    let graph = GpioWiring {
        components: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_components(&graph).unwrap();

    // LED should be on immediately — no step needed
    assert_eq!(
        sys.components().unwrap().led_on(0),
        Ok(true),
        "LED should sync to current GPIO output on load_components()"
    );
}

#[test]
fn unload_circuit_clears() {
    let mut sys = PicoSystem::new();
    sys.load_components(&led_button_graph()).unwrap();
    sys.unload_components();
    assert!(sys.components().is_none());
}

#[test]
fn unload_circuit_resets_gpio_input() {
    let mut sys = PicoSystem::new();
    let graph = led_button_graph();
    sys.load_components(&graph).unwrap();
    sys.press_button(1).unwrap();
    assert_ne!(sys.soc().pin_levels() & (1 << 10), 0);
    sys.unload_components();
    // Step to refresh GPIO input
    sys.step_one();
    assert_eq!(sys.soc().pin_levels() & (1 << 10), 0);
}

#[test]
fn press_button_propagates_to_soc() {
    let mut sys = PicoSystem::new();
    sys.load_components(&led_button_graph()).unwrap();
    sys.press_button(1).unwrap();
    // GPIO10 should be visible in pin levels (input, no OE)
    assert_ne!(sys.soc().pin_levels() & (1 << 10), 0);
}

#[test]
fn release_button_clears_soc_input() {
    let mut sys = PicoSystem::new();
    sys.load_components(&led_button_graph()).unwrap();
    sys.press_button(1).unwrap();
    sys.release_button(1).unwrap();
    assert_eq!(sys.soc().pin_levels() & (1 << 10), 0);
}

#[test]
fn button_press_mid_run_affects_gpio_input() {
    let mut sys = PicoSystem::new();
    let graph = GpioWiring {
        components: vec![button("BTN1")],
        connections: vec![conn(10, 0, "out")],
    };
    sys.load_components(&graph).unwrap();

    // Run a few steps without pressing — GPIO10 should stay low
    sys.run_until(mimop_core::time::Tick(5));
    assert_eq!(
        sys.soc().pin_levels() & (1 << 10),
        0,
        "GPIO10 low before press"
    );

    sys.press_button(0).unwrap();
    assert_ne!(
        sys.soc().pin_levels() & (1 << 10),
        0,
        "GPIO10 high immediately after press"
    );

    // Continue running — button should remain pressed
    sys.run_until(mimop_core::time::Tick(10));
    assert_ne!(
        sys.soc().pin_levels() & (1 << 10),
        0,
        "GPIO10 still high after more steps"
    );

    sys.release_button(0).unwrap();
    assert_eq!(
        sys.soc().pin_levels() & (1 << 10),
        0,
        "GPIO10 low immediately after release"
    );

    // Continue running — should stay low
    sys.run_until(mimop_core::time::Tick(15));
    assert_eq!(
        sys.soc().pin_levels() & (1 << 10),
        0,
        "GPIO10 still low after more steps"
    );
}

#[test]
fn step_one_propagates_output_to_circuit_leds() {
    let mut sys = PicoSystem::new();
    let graph = GpioWiring {
        components: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_components(&graph).unwrap();

    // GPIO15_CTRL FUNCSEL = SIO (5)
    sys.soc_mut().write_io_bank0(0x40014000 + 15 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x020, 1 << 15);
    sys.soc_mut().write_sio(0x010, 1 << 15);

    // Step to resolve GPIO
    sys.step_one();

    let circuit = sys.components().unwrap();
    assert_eq!(circuit.led_on(0), Ok(true));
}

#[test]
fn step_one_led_turns_off_when_gpio_goes_low() {
    let mut sys = PicoSystem::new();
    let graph = GpioWiring {
        components: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_components(&graph).unwrap();

    sys.soc_mut().write_io_bank0(0x40014000 + 15 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x020, 1 << 15);
    sys.soc_mut().write_sio(0x010, 1 << 15);
    sys.step_one();
    assert_eq!(sys.components().unwrap().led_on(0), Ok(true));

    sys.soc_mut().write_sio(0x010, 0);
    sys.step_one();
    assert_eq!(sys.components().unwrap().led_on(0), Ok(false));
}

#[test]
fn press_button_no_circuit_returns_error() {
    let mut sys = PicoSystem::new();
    assert_eq!(sys.press_button(0), Err(PicoComponentError::NoComponents));
}

#[test]
fn release_button_no_circuit_returns_error() {
    let mut sys = PicoSystem::new();
    assert_eq!(sys.release_button(0), Err(PicoComponentError::NoComponents));
}

#[test]
fn press_button_wrong_type_returns_error() {
    let mut sys = PicoSystem::new();
    sys.load_components(&led_button_graph()).unwrap();
    // Component 0 is LED, not button
    assert!(matches!(
        sys.press_button(0),
        Err(PicoComponentError::Runtime(_))
    ));
}

#[test]
fn load_circuit_invalid_graph_returns_error() {
    let mut sys = PicoSystem::new();
    let graph = GpioWiring {
        components: vec![led("LED1")],
        connections: vec![conn(30, 0, "anode")], // invalid GPIO
    };
    assert!(matches!(
        sys.load_components(&graph),
        Err(PicoComponentError::Compile(_))
    ));
}

#[test]
fn load_circuit_replaces_on_success() {
    let mut sys = PicoSystem::new();
    let graph1 = GpioWiring {
        components: vec![button("BTN1")],
        connections: vec![conn(10, 0, "out")],
    };
    sys.load_components(&graph1).unwrap();
    assert_eq!(sys.components().unwrap().component_count(), 1);

    let graph2 = GpioWiring {
        components: vec![led("LED1"), button("BTN2")],
        connections: vec![conn(15, 0, "anode"), conn(20, 1, "out")],
    };
    sys.load_components(&graph2).unwrap();
    assert_eq!(sys.components().unwrap().component_count(), 2);
}

#[test]
fn load_circuit_preserves_on_failure() {
    let mut sys = PicoSystem::new();
    let graph1 = GpioWiring {
        components: vec![button("BTN1")],
        connections: vec![conn(10, 0, "out")],
    };
    sys.load_components(&graph1).unwrap();

    let bad_graph = GpioWiring {
        components: vec![led("LED1")],
        connections: vec![conn(30, 0, "anode")],
    };
    assert!(sys.load_components(&bad_graph).is_err());

    // Old circuit should still be there
    assert_eq!(sys.components().unwrap().component_count(), 1);
}

#[test]
fn no_circuit_step_one_works() {
    let mut sys = PicoSystem::new();
    // Should not panic without circuit
    sys.step_one();
}

#[test]
fn no_circuit_run_until_works() {
    let mut sys = PicoSystem::new();
    sys.run_until(mimop_core::time::Tick(10));
}

#[test]
fn run_until_with_observer_sees_pico_system() {
    let mut sys = PicoSystem::new();
    let graph = GpioWiring {
        components: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_components(&graph).unwrap();

    let mut observed = false;
    sys.run_until_with(mimop_core::time::Tick(3), |pico| {
        // Observer should be able to query circuit
        assert!(pico.components().is_some());
        observed = true;
    });
    assert!(observed);
}

#[test]
fn unload_circuit_preserves_board_and_external_gpio() {
    let mut sys = PicoSystem::new();
    sys.set_usb_attached(true); // board layer: GPIO24
    sys.set_gpio_input(1 << 0); // external layer: GPIO0

    let graph = led_button_graph();
    sys.load_components(&graph).unwrap();
    sys.press_button(1).unwrap(); // circuit layer: GPIO10

    sys.unload_components();

    // Board and external layers should be preserved
    let levels = sys.soc().pin_levels();
    assert_ne!(levels & (1 << 24), 0, "board layer preserved");
    assert_ne!(levels & (1 << 0), 0, "external layer preserved");
    assert_eq!(levels & (1 << 10), 0, "circuit layer cleared");
}

#[test]
fn circuit_component_state_accessible() {
    let mut sys = PicoSystem::new();
    sys.load_components(&led_button_graph()).unwrap();
    let circuit = sys.components().unwrap();
    assert_eq!(
        circuit.component_state(0),
        Some(&ComponentState::Led { on: false })
    );
    assert_eq!(
        circuit.component_state(1),
        Some(&ComponentState::PushButton { pressed: false })
    );
}
