use crate::components::gpio::compile::{CompileError, GpioConnectionTable};
use crate::components::gpio::component::ComponentType;
use crate::components::gpio::graph::GpioWiring;

/// Per-component dynamic state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentState {
    Led { on: bool },
    PushButton { pressed: bool },
}

/// Runtime error for external circuit operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    /// The component index is out of range.
    ComponentIndexOutOfRange { component_index: usize },
    /// The component at this index is not the expected type.
    WrongComponentType {
        component_index: usize,
        expected: &'static str,
        actual: &'static str,
    },
}

/// External circuit runtime: manages compiled connection table and component states.
///
/// Typical usage in the emulation loop:
/// 1. `set_button(idx, pressed)` — user presses/releases a button
/// 2. `sys.set_circuit_gpio_input(circuit.compute_gpio_input())` — update SoC input
/// 3. `sys.step_one()` — execute one emulation step
/// 4. `circuit.propagate_output(sys.pin_levels())` — update LED states from SoC output
///
/// After construction, call `propagate_output(sys.pin_levels())` once to sync
/// LED states with the current SoC output levels.
pub struct GpioComponents {
    table: GpioConnectionTable,
    component_states: Vec<ComponentState>,
}

impl GpioComponents {
    /// Compile a circuit graph and initialize all component states.
    ///
    /// LEDs start as off, buttons start as not pressed.
    pub fn new(graph: &GpioWiring) -> Result<Self, CompileError> {
        let table = GpioConnectionTable::compile(graph)?;
        let component_states: Vec<ComponentState> = graph
            .components
            .iter()
            .map(|d| match d.component_type {
                ComponentType::Led => ComponentState::Led { on: false },
                ComponentType::PushButton => ComponentState::PushButton { pressed: false },
            })
            .collect();
        Ok(GpioComponents {
            table,
            component_states,
        })
    }

    /// Compute the `circuit_gpio_input` bitmask from driver component states.
    ///
    /// For each pressed button, sets the corresponding GPIO bit to 1.
    /// Unpressed buttons contribute 0 (no effect on the OR-merged input).
    pub fn compute_gpio_input(&self) -> u64 {
        let mut mask: u64 = 0;
        for (idx, state) in self.component_states.iter().enumerate() {
            if let ComponentState::PushButton { pressed: true } = state
                && let Some(gpio) = self.table.component_driver_gpio(idx)
            {
                mask |= 1u64 << gpio;
            }
        }
        mask
    }

    /// Update observer component states from the SoC's `pin_levels()`.
    ///
    /// For each GPIO with observer entries (e.g., LEDs), reads the
    /// corresponding bit from `pin_levels` and updates the component state.
    pub fn propagate_output(&mut self, pin_levels: u64) {
        for gpio in 0..(self.table.gpio_count() as u8) {
            let bit = (pin_levels >> gpio) & 1 != 0;
            for entry in self.table.observers(gpio) {
                if let Some(ComponentState::Led { on }) =
                    self.component_states.get_mut(entry.component_index)
                {
                    *on = bit;
                }
            }
        }
    }

    /// Set a button's pressed state.
    ///
    /// Returns `RuntimeError` if `component_index` is out of range or the
    /// component is not a `PushButton`.
    pub fn set_button(
        &mut self,
        component_index: usize,
        pressed: bool,
    ) -> Result<(), RuntimeError> {
        let state = self
            .component_states
            .get_mut(component_index)
            .ok_or(RuntimeError::ComponentIndexOutOfRange { component_index })?;
        match state {
            ComponentState::PushButton { pressed: p } => {
                *p = pressed;
                Ok(())
            }
            ComponentState::Led { .. } => Err(RuntimeError::WrongComponentType {
                component_index,
                expected: "PushButton",
                actual: "Led",
            }),
        }
    }

    /// Query whether an LED is on.
    ///
    /// Returns `RuntimeError` if `component_index` is out of range or the
    /// component is not an `Led`.
    pub fn led_on(&self, component_index: usize) -> Result<bool, RuntimeError> {
        let state = self
            .component_states
            .get(component_index)
            .ok_or(RuntimeError::ComponentIndexOutOfRange { component_index })?;
        match state {
            ComponentState::Led { on } => Ok(*on),
            ComponentState::PushButton { .. } => Err(RuntimeError::WrongComponentType {
                component_index,
                expected: "Led",
                actual: "PushButton",
            }),
        }
    }

    /// Get the component state for a component by index.
    pub fn component_state(&self, component_index: usize) -> Option<&ComponentState> {
        self.component_states.get(component_index)
    }

    /// Get a reference to the compiled connection table.
    pub fn table(&self) -> &GpioConnectionTable {
        &self.table
    }

    /// Number of components in the circuit.
    pub fn component_count(&self) -> usize {
        self.component_states.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::gpio::graph::{ComponentInstance, Connection};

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

    fn make_led_button_circuit() -> GpioComponents {
        let g = GpioWiring {
            components: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        GpioComponents::new(&g).unwrap()
    }

    #[test]
    fn initial_led_off() {
        let c = make_led_button_circuit();
        assert_eq!(c.led_on(0), Ok(false));
    }

    #[test]
    fn initial_button_not_pressed() {
        let c = make_led_button_circuit();
        assert_eq!(
            c.component_state(1),
            Some(&ComponentState::PushButton { pressed: false })
        );
    }

    #[test]
    fn initial_gpio_input_zero() {
        let c = make_led_button_circuit();
        assert_eq!(c.compute_gpio_input(), 0);
    }

    #[test]
    fn button_press_sets_gpio_bit() {
        let mut c = make_led_button_circuit();
        c.set_button(1, true).unwrap();
        assert_eq!(c.compute_gpio_input(), 1u64 << 15);
    }

    #[test]
    fn button_release_clears_gpio_bit() {
        let mut c = make_led_button_circuit();
        c.set_button(1, true).unwrap();
        c.set_button(1, false).unwrap();
        assert_eq!(c.compute_gpio_input(), 0);
    }

    #[test]
    fn propagate_output_turns_led_on() {
        let mut c = make_led_button_circuit();
        c.propagate_output(1u64 << 25); // GPIO25 high
        assert_eq!(c.led_on(0), Ok(true));
    }

    #[test]
    fn propagate_output_turns_led_off() {
        let mut c = make_led_button_circuit();
        c.propagate_output(1u64 << 25);
        c.propagate_output(0);
        assert_eq!(c.led_on(0), Ok(false));
    }

    #[test]
    fn propagate_output_unrelated_gpio_no_effect() {
        let mut c = make_led_button_circuit();
        c.propagate_output(1u64 << 10); // GPIO10, not connected
        assert_eq!(c.led_on(0), Ok(false));
    }

    #[test]
    fn multiple_buttons_independent() {
        let g = GpioWiring {
            components: vec![button("B1"), button("B2")],
            connections: vec![conn(10, 0, "out"), conn(20, 1, "out")],
        };
        let mut c = GpioComponents::new(&g).unwrap();
        c.set_button(0, true).unwrap();
        assert_eq!(c.compute_gpio_input(), 1u64 << 10);
        c.set_button(1, true).unwrap();
        assert_eq!(c.compute_gpio_input(), (1u64 << 10) | (1u64 << 20));
        c.set_button(0, false).unwrap();
        assert_eq!(c.compute_gpio_input(), 1u64 << 20);
    }

    #[test]
    fn two_leds_same_gpio_both_update() {
        let g = GpioWiring {
            components: vec![led("A"), led("B")],
            connections: vec![conn(25, 0, "anode"), conn(25, 1, "anode")],
        };
        let mut c = GpioComponents::new(&g).unwrap();
        c.propagate_output(1u64 << 25);
        assert_eq!(c.led_on(0), Ok(true));
        assert_eq!(c.led_on(1), Ok(true));
    }

    #[test]
    fn set_button_out_of_range() {
        let mut c = make_led_button_circuit();
        assert_eq!(
            c.set_button(99, true),
            Err(RuntimeError::ComponentIndexOutOfRange {
                component_index: 99
            })
        );
    }

    #[test]
    fn set_button_wrong_type() {
        let mut c = make_led_button_circuit();
        assert_eq!(
            c.set_button(0, true), // component 0 is LED
            Err(RuntimeError::WrongComponentType {
                component_index: 0,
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
            Err(RuntimeError::ComponentIndexOutOfRange {
                component_index: 99
            })
        );
    }

    #[test]
    fn led_on_wrong_type() {
        let c = make_led_button_circuit();
        assert_eq!(
            c.led_on(1), // component 1 is button
            Err(RuntimeError::WrongComponentType {
                component_index: 1,
                expected: "Led",
                actual: "PushButton",
            })
        );
    }

    #[test]
    fn unconnected_button_no_effect() {
        let g = GpioWiring {
            components: vec![button("BTN1")],
            connections: vec![], // not connected
        };
        let mut c = GpioComponents::new(&g).unwrap();
        c.set_button(0, true).unwrap();
        assert_eq!(c.compute_gpio_input(), 0); // no GPIO mapped
    }

    #[test]
    fn empty_circuit() {
        let g = GpioWiring::default();
        let c = GpioComponents::new(&g).unwrap();
        assert_eq!(c.component_count(), 0);
        assert_eq!(c.compute_gpio_input(), 0);
    }
}
