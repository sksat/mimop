//! External circuit integration tests for XiaoRp2040System.

use essiun_circuit::device::DeviceType;
use essiun_circuit::graph::{CircuitGraph, Connection, DeviceInstance};
use essiun_circuit::runtime::DeviceState;
use essiun_xiao_rp2040::{XiaoRp2040CircuitError, XiaoRp2040System};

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

fn led_button_graph() -> CircuitGraph {
    CircuitGraph {
        devices: vec![led("LED1"), button("BTN1")],
        connections: vec![conn(15, 0, "anode"), conn(10, 1, "out")],
    }
}

// --- load_circuit / unload_circuit ---

#[test]
fn load_circuit_succeeds() {
    let mut sys = XiaoRp2040System::new();
    assert!(sys.circuit().is_none());
    sys.load_circuit(&led_button_graph()).unwrap();
    assert!(sys.circuit().is_some());
}

#[test]
fn load_circuit_initial_led_sync() {
    let mut sys = XiaoRp2040System::new();
    let graph = led_button_graph();
    sys.load_circuit(&graph).unwrap();
    let circuit = sys.circuit().unwrap();
    assert_eq!(circuit.led_on(0), Ok(false));
}

#[test]
fn load_circuit_syncs_led_to_current_gpio_output() {
    let mut sys = XiaoRp2040System::new();

    // Drive GPIO15 high BEFORE loading circuit
    sys.soc_mut().write_io_bank0(0x40014000 + 15 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x020, 1 << 15);
    sys.soc_mut().write_sio(0x010, 1 << 15);
    sys.step_one();

    let graph = CircuitGraph {
        devices: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    assert_eq!(
        sys.circuit().unwrap().led_on(0),
        Ok(true),
        "LED should sync to current GPIO output on load_circuit()"
    );
}

#[test]
fn unload_circuit_clears() {
    let mut sys = XiaoRp2040System::new();
    sys.load_circuit(&led_button_graph()).unwrap();
    sys.unload_circuit();
    assert!(sys.circuit().is_none());
}

#[test]
fn unload_circuit_resets_gpio_input() {
    let mut sys = XiaoRp2040System::new();
    let graph = led_button_graph();
    sys.load_circuit(&graph).unwrap();
    sys.press_button(1).unwrap();
    assert_ne!(sys.soc().pin_levels() & (1 << 10), 0);
    sys.unload_circuit();
    sys.step_one();
    assert_eq!(sys.soc().pin_levels() & (1 << 10), 0);
}

// --- Button press/release ---

#[test]
fn press_button_propagates_to_soc() {
    let mut sys = XiaoRp2040System::new();
    sys.load_circuit(&led_button_graph()).unwrap();
    sys.press_button(1).unwrap();
    assert_ne!(sys.soc().pin_levels() & (1 << 10), 0);
}

#[test]
fn release_button_clears_soc_input() {
    let mut sys = XiaoRp2040System::new();
    sys.load_circuit(&led_button_graph()).unwrap();
    sys.press_button(1).unwrap();
    sys.release_button(1).unwrap();
    assert_eq!(sys.soc().pin_levels() & (1 << 10), 0);
}

// --- Mid-run press/release ---

#[test]
fn button_press_mid_run_affects_gpio_input() {
    let mut sys = XiaoRp2040System::new();
    let graph = CircuitGraph {
        devices: vec![button("BTN1")],
        connections: vec![conn(10, 0, "out")],
    };
    sys.load_circuit(&graph).unwrap();

    sys.run_until(essiun_core::time::Tick(5));
    assert_eq!(sys.soc().pin_levels() & (1 << 10), 0);

    sys.press_button(0).unwrap();
    assert_ne!(sys.soc().pin_levels() & (1 << 10), 0);

    sys.run_until(essiun_core::time::Tick(10));
    assert_ne!(sys.soc().pin_levels() & (1 << 10), 0);

    sys.release_button(0).unwrap();
    assert_eq!(sys.soc().pin_levels() & (1 << 10), 0);
}

// --- step_one propagation ---

#[test]
fn step_one_propagates_output_to_circuit_leds() {
    let mut sys = XiaoRp2040System::new();
    let graph = CircuitGraph {
        devices: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    sys.soc_mut().write_io_bank0(0x40014000 + 15 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x020, 1 << 15);
    sys.soc_mut().write_sio(0x010, 1 << 15);
    sys.step_one();

    assert_eq!(sys.circuit().unwrap().led_on(0), Ok(true));
}

#[test]
fn step_one_led_turns_off_when_gpio_goes_low() {
    let mut sys = XiaoRp2040System::new();
    let graph = CircuitGraph {
        devices: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    sys.soc_mut().write_io_bank0(0x40014000 + 15 * 8 + 4, 5);
    sys.soc_mut().write_sio(0x020, 1 << 15);
    sys.soc_mut().write_sio(0x010, 1 << 15);
    sys.step_one();
    assert_eq!(sys.circuit().unwrap().led_on(0), Ok(true));

    sys.soc_mut().write_sio(0x010, 0);
    sys.step_one();
    assert_eq!(sys.circuit().unwrap().led_on(0), Ok(false));
}

// --- Error cases ---

#[test]
fn press_button_no_circuit_returns_error() {
    let mut sys = XiaoRp2040System::new();
    assert_eq!(
        sys.press_button(0),
        Err(XiaoRp2040CircuitError::NoCircuitLoaded)
    );
}

#[test]
fn release_button_no_circuit_returns_error() {
    let mut sys = XiaoRp2040System::new();
    assert_eq!(
        sys.release_button(0),
        Err(XiaoRp2040CircuitError::NoCircuitLoaded)
    );
}

#[test]
fn press_button_wrong_type_returns_error() {
    let mut sys = XiaoRp2040System::new();
    sys.load_circuit(&led_button_graph()).unwrap();
    assert!(matches!(
        sys.press_button(0),
        Err(XiaoRp2040CircuitError::Runtime(_))
    ));
}

#[test]
fn load_circuit_invalid_graph_returns_error() {
    let mut sys = XiaoRp2040System::new();
    let graph = CircuitGraph {
        devices: vec![led("LED1")],
        connections: vec![conn(30, 0, "anode")],
    };
    assert!(matches!(
        sys.load_circuit(&graph),
        Err(XiaoRp2040CircuitError::Compile(_))
    ));
}

// --- Replace / preserve on failure ---

#[test]
fn load_circuit_replaces_on_success() {
    let mut sys = XiaoRp2040System::new();
    let graph1 = CircuitGraph {
        devices: vec![button("BTN1")],
        connections: vec![conn(10, 0, "out")],
    };
    sys.load_circuit(&graph1).unwrap();
    assert_eq!(sys.circuit().unwrap().device_count(), 1);

    let graph2 = CircuitGraph {
        devices: vec![led("LED1"), button("BTN2")],
        connections: vec![conn(15, 0, "anode"), conn(20, 1, "out")],
    };
    sys.load_circuit(&graph2).unwrap();
    assert_eq!(sys.circuit().unwrap().device_count(), 2);
}

#[test]
fn load_circuit_preserves_on_failure() {
    let mut sys = XiaoRp2040System::new();
    let graph1 = CircuitGraph {
        devices: vec![button("BTN1")],
        connections: vec![conn(10, 0, "out")],
    };
    sys.load_circuit(&graph1).unwrap();

    let bad_graph = CircuitGraph {
        devices: vec![led("LED1")],
        connections: vec![conn(30, 0, "anode")],
    };
    assert!(sys.load_circuit(&bad_graph).is_err());
    assert_eq!(sys.circuit().unwrap().device_count(), 1);
}

// --- No circuit: basic operations still work ---

#[test]
fn no_circuit_step_one_works() {
    let mut sys = XiaoRp2040System::new();
    sys.step_one();
}

#[test]
fn no_circuit_run_until_works() {
    let mut sys = XiaoRp2040System::new();
    sys.run_until(essiun_core::time::Tick(10));
}

// --- run_until_with observer ---

#[test]
fn run_until_with_observer_sees_system() {
    let mut sys = XiaoRp2040System::new();
    let graph = CircuitGraph {
        devices: vec![led("LED1")],
        connections: vec![conn(15, 0, "anode")],
    };
    sys.load_circuit(&graph).unwrap();

    let mut observed = false;
    sys.run_until_with(essiun_core::time::Tick(3), |xiao| {
        assert!(xiao.circuit().is_some());
        observed = true;
    });
    assert!(observed);
}

// --- Unload preserves external GPIO layer ---

#[test]
fn unload_circuit_preserves_external_gpio() {
    let mut sys = XiaoRp2040System::new();
    sys.set_gpio_input(1 << 0); // external layer: GPIO0

    let graph = led_button_graph();
    sys.load_circuit(&graph).unwrap();
    sys.press_button(1).unwrap(); // circuit layer: GPIO10

    sys.unload_circuit();

    let levels = sys.soc().pin_levels();
    assert_ne!(levels & (1 << 0), 0, "external layer preserved");
    assert_eq!(levels & (1 << 10), 0, "circuit layer cleared");
}

// --- Circuit device state queries ---

#[test]
fn circuit_device_state_accessible() {
    let mut sys = XiaoRp2040System::new();
    sys.load_circuit(&led_button_graph()).unwrap();
    let circuit = sys.circuit().unwrap();
    assert_eq!(
        circuit.device_state(0),
        Some(&DeviceState::Led { on: false })
    );
    assert_eq!(
        circuit.device_state(1),
        Some(&DeviceState::PushButton { pressed: false })
    );
}
