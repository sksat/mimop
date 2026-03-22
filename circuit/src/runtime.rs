use crate::compile::{CompileError, GpioConnectionTable};
use crate::device::DeviceType;
use crate::graph::CircuitGraph;

/// Per-device dynamic state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceState {
    Led { on: bool },
    PushButton { pressed: bool },
}

/// Runtime error for external circuit operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    /// The device index is out of range.
    DeviceIndexOutOfRange { device_index: usize },
    /// The device at this index is not the expected type.
    WrongDeviceType {
        device_index: usize,
        expected: &'static str,
        actual: &'static str,
    },
}

/// External circuit runtime: manages compiled connection table and device states.
///
/// Typical usage in the emulation loop (E4 PicoSystem integration):
/// 1. `set_button(idx, pressed)` — user presses/releases a button
/// 2. `sys.set_circuit_gpio_input(circuit.compute_gpio_input())` — update SoC input
/// 3. `sys.step_one()` — execute one emulation step
/// 4. `circuit.propagate_output(sys.pin_levels())` — update LED states from SoC output
///
/// After construction, call `propagate_output(sys.pin_levels())` once to sync
/// LED states with the current SoC output levels.
pub struct ExternalCircuit {
    table: GpioConnectionTable,
    device_states: Vec<DeviceState>,
}

impl ExternalCircuit {
    /// Compile a circuit graph and initialize all device states.
    ///
    /// LEDs start as off, buttons start as not pressed.
    pub fn new(graph: &CircuitGraph) -> Result<Self, CompileError> {
        let table = GpioConnectionTable::compile(graph)?;
        let device_states: Vec<DeviceState> = graph
            .devices
            .iter()
            .map(|d| match d.device_type {
                DeviceType::Led => DeviceState::Led { on: false },
                DeviceType::PushButton => DeviceState::PushButton { pressed: false },
            })
            .collect();
        Ok(ExternalCircuit {
            table,
            device_states,
        })
    }

    /// Compute the `circuit_gpio_input` bitmask from driver device states.
    ///
    /// For each pressed button, sets the corresponding GPIO bit to 1.
    /// Unpressed buttons contribute 0 (no effect on the OR-merged input).
    pub fn compute_gpio_input(&self) -> u32 {
        let mut mask: u32 = 0;
        for (idx, state) in self.device_states.iter().enumerate() {
            if let DeviceState::PushButton { pressed: true } = state {
                if let Some(gpio) = self.table.device_driver_gpio(idx) {
                    mask |= 1u32 << gpio;
                }
            }
        }
        mask
    }

    /// Update observer device states from the SoC's `pin_levels()`.
    ///
    /// For each GPIO with observer entries (e.g., LEDs), reads the
    /// corresponding bit from `pin_levels` and updates the device state.
    pub fn propagate_output(&mut self, pin_levels: u32) {
        for gpio in 0..(self.table.gpio_count() as u8) {
            let bit = (pin_levels >> gpio) & 1 != 0;
            for entry in self.table.observers(gpio) {
                if let Some(DeviceState::Led { on }) =
                    self.device_states.get_mut(entry.device_index)
                {
                    *on = bit;
                }
            }
        }
    }

    /// Set a button's pressed state.
    ///
    /// Returns `RuntimeError` if `device_index` is out of range or the
    /// device is not a `PushButton`.
    pub fn set_button(&mut self, device_index: usize, pressed: bool) -> Result<(), RuntimeError> {
        let state = self
            .device_states
            .get_mut(device_index)
            .ok_or(RuntimeError::DeviceIndexOutOfRange { device_index })?;
        match state {
            DeviceState::PushButton { pressed: p } => {
                *p = pressed;
                Ok(())
            }
            DeviceState::Led { .. } => Err(RuntimeError::WrongDeviceType {
                device_index,
                expected: "PushButton",
                actual: "Led",
            }),
        }
    }

    /// Query whether an LED is on.
    ///
    /// Returns `RuntimeError` if `device_index` is out of range or the
    /// device is not an `Led`.
    pub fn led_on(&self, device_index: usize) -> Result<bool, RuntimeError> {
        let state = self
            .device_states
            .get(device_index)
            .ok_or(RuntimeError::DeviceIndexOutOfRange { device_index })?;
        match state {
            DeviceState::Led { on } => Ok(*on),
            DeviceState::PushButton { .. } => Err(RuntimeError::WrongDeviceType {
                device_index,
                expected: "Led",
                actual: "PushButton",
            }),
        }
    }

    /// Get the device state for a device by index.
    pub fn device_state(&self, device_index: usize) -> Option<&DeviceState> {
        self.device_states.get(device_index)
    }

    /// Get a reference to the compiled connection table.
    pub fn table(&self) -> &GpioConnectionTable {
        &self.table
    }

    /// Number of devices in the circuit.
    pub fn device_count(&self) -> usize {
        self.device_states.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Connection, DeviceInstance};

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

    fn make_led_button_circuit() -> ExternalCircuit {
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        ExternalCircuit::new(&g).unwrap()
    }

    // --- Initial state ---

    #[test]
    fn initial_led_off() {
        let c = make_led_button_circuit();
        assert_eq!(c.led_on(0), Ok(false));
    }

    #[test]
    fn initial_button_not_pressed() {
        let c = make_led_button_circuit();
        assert_eq!(
            c.device_state(1),
            Some(&DeviceState::PushButton { pressed: false })
        );
    }

    #[test]
    fn initial_gpio_input_zero() {
        let c = make_led_button_circuit();
        assert_eq!(c.compute_gpio_input(), 0);
    }

    // --- Button press/release ---

    #[test]
    fn button_press_sets_gpio_bit() {
        let mut c = make_led_button_circuit();
        c.set_button(1, true).unwrap();
        assert_eq!(c.compute_gpio_input(), 1u32 << 15);
    }

    #[test]
    fn button_release_clears_gpio_bit() {
        let mut c = make_led_button_circuit();
        c.set_button(1, true).unwrap();
        c.set_button(1, false).unwrap();
        assert_eq!(c.compute_gpio_input(), 0);
    }

    // --- LED propagation ---

    #[test]
    fn propagate_output_turns_led_on() {
        let mut c = make_led_button_circuit();
        c.propagate_output(1u32 << 25); // GPIO25 high
        assert_eq!(c.led_on(0), Ok(true));
    }

    #[test]
    fn propagate_output_turns_led_off() {
        let mut c = make_led_button_circuit();
        c.propagate_output(1u32 << 25); // on
        c.propagate_output(0); // off
        assert_eq!(c.led_on(0), Ok(false));
    }

    #[test]
    fn propagate_output_unrelated_gpio_no_effect() {
        let mut c = make_led_button_circuit();
        c.propagate_output(1u32 << 10); // GPIO10, not connected
        assert_eq!(c.led_on(0), Ok(false));
    }

    // --- Multiple devices ---

    #[test]
    fn multiple_buttons_independent() {
        let g = CircuitGraph {
            devices: vec![button("B1"), button("B2")],
            connections: vec![conn(10, 0, "out"), conn(20, 1, "out")],
        };
        let mut c = ExternalCircuit::new(&g).unwrap();
        c.set_button(0, true).unwrap();
        assert_eq!(c.compute_gpio_input(), 1u32 << 10);
        c.set_button(1, true).unwrap();
        assert_eq!(c.compute_gpio_input(), (1u32 << 10) | (1u32 << 20));
        c.set_button(0, false).unwrap();
        assert_eq!(c.compute_gpio_input(), 1u32 << 20);
    }

    #[test]
    fn two_leds_same_gpio_both_update() {
        let g = CircuitGraph {
            devices: vec![led("A"), led("B")],
            connections: vec![conn(25, 0, "anode"), conn(25, 1, "anode")],
        };
        let mut c = ExternalCircuit::new(&g).unwrap();
        c.propagate_output(1u32 << 25);
        assert_eq!(c.led_on(0), Ok(true));
        assert_eq!(c.led_on(1), Ok(true));
    }

    // --- Error cases ---

    #[test]
    fn set_button_out_of_range() {
        let mut c = make_led_button_circuit();
        assert_eq!(
            c.set_button(99, true),
            Err(RuntimeError::DeviceIndexOutOfRange { device_index: 99 })
        );
    }

    #[test]
    fn set_button_wrong_type() {
        let mut c = make_led_button_circuit();
        assert_eq!(
            c.set_button(0, true), // device 0 is LED
            Err(RuntimeError::WrongDeviceType {
                device_index: 0,
                expected: "PushButton",
                actual: "Led",
            })
        );
    }

    #[test]
    fn led_on_out_of_range() {
        let c = make_led_button_circuit();
        assert_eq!(
            c.led_on(99),
            Err(RuntimeError::DeviceIndexOutOfRange { device_index: 99 })
        );
    }

    #[test]
    fn led_on_wrong_type() {
        let c = make_led_button_circuit();
        assert_eq!(
            c.led_on(1), // device 1 is button
            Err(RuntimeError::WrongDeviceType {
                device_index: 1,
                expected: "Led",
                actual: "PushButton",
            })
        );
    }

    // --- Unconnected devices ---

    #[test]
    fn unconnected_button_no_effect() {
        let g = CircuitGraph {
            devices: vec![button("BTN1")],
            connections: vec![], // not connected
        };
        let mut c = ExternalCircuit::new(&g).unwrap();
        c.set_button(0, true).unwrap();
        assert_eq!(c.compute_gpio_input(), 0); // no GPIO mapped
    }

    #[test]
    fn empty_circuit() {
        let g = CircuitGraph::default();
        let c = ExternalCircuit::new(&g).unwrap();
        assert_eq!(c.device_count(), 0);
        assert_eq!(c.compute_gpio_input(), 0);
    }
}
