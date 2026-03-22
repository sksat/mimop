use crate::device::PortDirection;
use crate::graph::{CircuitGraph, ValidationError};

/// Default GPIO count for RP2040. Use `GpioConnectionTable::compile_with_gpio_count`
/// for SoCs with different pin counts.
pub const RP2040_GPIO_COUNT: usize = 30;

/// An observer entry: a device port that reads a GPIO pin's level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserverEntry {
    pub device_index: usize,
    pub port_index: u8,
}

/// A driver entry: a device port that drives a GPIO pin's level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverEntry {
    pub device_index: usize,
    pub port_index: u8,
}

/// Compiled GPIO connection table for efficient runtime lookup.
///
/// This is the "GPIO signal kind" table. Future signal kinds (UART, SPI, etc.)
/// would be separate tables compiled alongside this one.
#[derive(Debug)]
pub struct GpioConnectionTable {
    /// Number of GPIO pins this table was compiled for.
    gpio_count: usize,
    /// Per-GPIO list of observer devices (sorted by (device_index, port_index)).
    observers: Vec<Vec<ObserverEntry>>,
    /// Per-GPIO driver device (at most one Output port per GPIO).
    drivers: Vec<Option<DriverEntry>>,
    /// Reverse map: device_index → GPIO pin it drives (for Output devices).
    /// `None` if the device has no driver connection.
    device_driver_gpio: Vec<Option<u8>>,
}

/// Error from compiling a [`CircuitGraph`] into a [`GpioConnectionTable`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    /// The graph failed validation.
    ValidationErrors(Vec<ValidationError>),
}

impl GpioConnectionTable {
    /// Compile a validated [`CircuitGraph`] into a flat connection table.
    ///
    /// Uses `RP2040_GPIO_COUNT` (30) as the GPIO count.
    /// For other SoCs, use [`compile_with_gpio_count`](Self::compile_with_gpio_count).
    pub fn compile(graph: &CircuitGraph) -> Result<Self, CompileError> {
        Self::compile_with_gpio_count(graph, RP2040_GPIO_COUNT)
    }

    /// Compile with an explicit GPIO count.
    ///
    /// Calls `validate_with_gpio_count()` internally. If validation fails, returns
    /// [`CompileError::ValidationErrors`].
    pub fn compile_with_gpio_count(
        graph: &CircuitGraph,
        gpio_count: usize,
    ) -> Result<Self, CompileError> {
        if let Err(errs) = graph.validate_with_gpio_count(gpio_count) {
            return Err(CompileError::ValidationErrors(errs));
        }

        let mut observers: Vec<Vec<ObserverEntry>> = vec![Vec::new(); gpio_count];
        let mut drivers: Vec<Option<DriverEntry>> = vec![None; gpio_count];
        let mut device_driver_gpio: Vec<Option<u8>> = vec![None; graph.devices.len()];

        for conn in &graph.connections {
            let gpio = conn.gpio as usize;
            let device = &graph.devices[conn.device_index];
            let (port_index, port_def) = device
                .device_type
                .find_port(&conn.port)
                .expect("validated: port must exist");

            match port_def.direction {
                PortDirection::Input => {
                    observers[gpio].push(ObserverEntry {
                        device_index: conn.device_index,
                        port_index,
                    });
                }
                PortDirection::Output => {
                    debug_assert!(
                        drivers[gpio].is_none(),
                        "validated: at most one driver per GPIO"
                    );
                    drivers[gpio] = Some(DriverEntry {
                        device_index: conn.device_index,
                        port_index,
                    });
                    device_driver_gpio[conn.device_index] = Some(conn.gpio);
                }
            }
        }

        // Sort observers for deterministic order (permutation invariance)
        for obs in &mut observers {
            obs.sort_by_key(|e| (e.device_index, e.port_index));
        }

        Ok(GpioConnectionTable {
            gpio_count,
            observers,
            drivers,
            device_driver_gpio,
        })
    }

    /// Number of GPIO pins this table was compiled for.
    pub fn gpio_count(&self) -> usize {
        self.gpio_count
    }

    /// Get the observer entries for a GPIO pin.
    /// Returns an empty slice if `gpio >= GPIO_COUNT`.
    pub fn observers(&self, gpio: u8) -> &[ObserverEntry] {
        self.observers
            .get(gpio as usize)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Get the driver entry for a GPIO pin, if any.
    /// Returns `None` if `gpio >= GPIO_COUNT`.
    pub fn driver(&self, gpio: u8) -> Option<&DriverEntry> {
        self.drivers.get(gpio as usize).and_then(|d| d.as_ref())
    }

    /// Get the GPIO pin driven by a device, if any.
    /// Returns `None` if `device_index` is out of range or the device has no driver.
    pub fn device_driver_gpio(&self, device_index: usize) -> Option<u8> {
        self.device_driver_gpio.get(device_index).copied().flatten()
    }

    /// Number of devices in the compiled graph.
    pub fn device_count(&self) -> usize {
        self.device_driver_gpio.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceType;
    use crate::graph::{CircuitGraph, Connection, DeviceInstance};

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

    #[test]
    fn compile_empty_graph() {
        let g = CircuitGraph::default();
        let table = GpioConnectionTable::compile(&g).unwrap();
        for gpio in 0..30u8 {
            assert!(table.observers(gpio).is_empty());
            assert!(table.driver(gpio).is_none());
        }
    }

    #[test]
    fn compile_single_led_observer() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "anode")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        assert_eq!(table.observers(25).len(), 1);
        assert_eq!(table.observers(25)[0].device_index, 0);
        assert_eq!(table.observers(25)[0].port_index, 0);
        assert!(table.driver(25).is_none());
    }

    #[test]
    fn compile_single_button_driver() {
        let g = CircuitGraph {
            devices: vec![button("BTN1")],
            connections: vec![conn(15, 0, "out")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        assert!(table.observers(15).is_empty());
        let drv = table.driver(15).unwrap();
        assert_eq!(drv.device_index, 0);
        assert_eq!(drv.port_index, 0);
    }

    #[test]
    fn compile_mixed_input_output_same_gpio() {
        // LED (Input) + Button (Output) on same GPIO is valid
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(15, 0, "anode"), conn(15, 1, "out")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        assert_eq!(table.observers(15).len(), 1);
        assert!(table.driver(15).is_some());
    }

    #[test]
    fn compile_fanout_two_leds_same_gpio() {
        let g = CircuitGraph {
            devices: vec![led("LED1"), led("LED2")],
            connections: vec![conn(25, 0, "anode"), conn(25, 1, "anode")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        assert_eq!(table.observers(25).len(), 2);
        // Sorted by device_index
        assert_eq!(table.observers(25)[0].device_index, 0);
        assert_eq!(table.observers(25)[1].device_index, 1);
    }

    #[test]
    fn compile_invalid_graph_returns_error() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(30, 0, "anode")], // invalid GPIO
        };
        let err = GpioConnectionTable::compile(&g).unwrap_err();
        match err {
            CompileError::ValidationErrors(errs) => {
                assert!(!errs.is_empty());
            }
        }
    }

    #[test]
    fn port_index_matches_find_port() {
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        // LED "anode" is port index 0
        let (expected_idx, _) = DeviceType::Led.find_port("anode").unwrap();
        assert_eq!(table.observers(25)[0].port_index, expected_idx);
        // Button "out" is port index 0
        let (expected_idx, _) = DeviceType::PushButton.find_port("out").unwrap();
        assert_eq!(table.driver(15).unwrap().port_index, expected_idx);
    }

    #[test]
    fn device_driver_gpio_reverse_lookup() {
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        assert_eq!(table.device_driver_gpio(0), None); // LED is observer, not driver
        assert_eq!(table.device_driver_gpio(1), Some(15)); // Button drives GPIO15
    }

    #[test]
    fn compile_permutation_invariant() {
        let g1 = CircuitGraph {
            devices: vec![led("A"), led("B"), button("C")],
            connections: vec![
                conn(25, 0, "anode"),
                conn(25, 1, "anode"),
                conn(15, 2, "out"),
            ],
        };
        let mut g2 = g1.clone();
        g2.connections.reverse();

        let t1 = GpioConnectionTable::compile(&g1).unwrap();
        let t2 = GpioConnectionTable::compile(&g2).unwrap();

        // Same observers (sorted)
        assert_eq!(t1.observers(25), t2.observers(25));
        // Same driver
        assert_eq!(t1.driver(15), t2.driver(15));
    }

    #[test]
    fn other_gpios_unaffected() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "anode")],
        };
        let table = GpioConnectionTable::compile(&g).unwrap();
        for gpio in 0..30u8 {
            if gpio != 25 {
                assert!(table.observers(gpio).is_empty());
                assert!(table.driver(gpio).is_none());
            }
        }
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use crate::device::DeviceType;
    use crate::graph::{CircuitGraph, Connection, DeviceInstance};
    use proptest::prelude::*;

    fn arb_device_type() -> impl Strategy<Value = DeviceType> {
        prop_oneof![Just(DeviceType::Led), Just(DeviceType::PushButton),]
    }

    fn arb_device_instance() -> impl Strategy<Value = DeviceInstance> {
        (arb_device_type(), "[a-zA-Z0-9]{1,8}").prop_map(|(dt, label)| DeviceInstance {
            device_type: dt,
            label,
        })
    }

    fn arb_port_name() -> impl Strategy<Value = String> {
        prop_oneof![Just("anode".to_string()), Just("out".to_string()),]
    }

    fn arb_connection(max_device: usize) -> impl Strategy<Value = Connection> {
        (0..30u8, 0..max_device.max(1), arb_port_name()).prop_map(|(gpio, device_index, port)| {
            Connection {
                gpio,
                device_index,
                port,
            }
        })
    }

    fn arb_valid_circuit_graph() -> impl Strategy<Value = CircuitGraph> {
        proptest::collection::vec(arb_device_instance(), 1..6).prop_flat_map(|devices| {
            let n = devices.len();
            (
                Just(devices),
                proptest::collection::vec(arb_connection(n), 0..8),
            )
                .prop_map(|(devices, connections)| CircuitGraph {
                    devices,
                    connections,
                })
        })
    }

    proptest! {
        #[test]
        fn validated_graph_compiles_without_panic(g in arb_valid_circuit_graph()) {
            if g.validate().is_ok() {
                let table = GpioConnectionTable::compile(&g).unwrap();
                // Each connection appears exactly once in the table
                let mut total_entries = 0;
                for gpio in 0..30u8 {
                    total_entries += table.observers(gpio).len();
                    if table.driver(gpio).is_some() {
                        total_entries += 1;
                    }
                }
                // Deduplicated connections (unique (gpio, device_index, port) tuples)
                let mut unique = std::collections::HashSet::new();
                for conn in &g.connections {
                    unique.insert((conn.gpio, conn.device_index, conn.port.as_str()));
                }
                prop_assert_eq!(total_entries, unique.len());
            }
        }
    }
}
