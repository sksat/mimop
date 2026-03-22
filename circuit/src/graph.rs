use serde::{Deserialize, Serialize};

use crate::device::{DeviceType, PortDirection};

/// A device instance placed in the circuit.
///
/// The device's identity within a [`CircuitGraph`] is its index in the
/// `devices` Vec.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInstance {
    pub device_type: DeviceType,
    pub label: String,
}

/// A connection between a GPIO pin and a device port.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connection {
    /// GPIO pin number (0-29).
    pub gpio: u8,
    /// Index into [`CircuitGraph::devices`].
    pub device_index: usize,
    /// Port name on the device (must match a [`PortDef`](crate::device::PortDef) name).
    pub port: String,
}

/// User-defined external circuit graph (backend-normalized form).
///
/// The frontend/editor may use stable IDs for devices; this struct uses
/// Vec indices as device identity.  It is validated and then compiled
/// into a [`GpioConnectionTable`](crate::compile::GpioConnectionTable) for
/// efficient runtime use.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CircuitGraph {
    pub devices: Vec<DeviceInstance>,
    pub connections: Vec<Connection>,
}

/// Validation error for a [`CircuitGraph`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ValidationError {
    /// GPIO pin number is outside the valid range for this SoC.
    GpioOutOfRange { gpio: u8 },
    /// `device_index` refers to a non-existent device.
    DeviceIndexOutOfRange { device_index: usize },
    /// The named port does not exist on the device type.
    PortNotFound { device_index: usize, port: String },
    /// Multiple Output-direction devices are connected to the same GPIO pin.
    DriverConflict { gpio: u8 },
    /// The same device port is connected to more than one GPIO pin.
    DuplicatePortConnection { device_index: usize, port: String },
    /// Exact duplicate connection (same gpio, device_index, port).
    DuplicateConnection {
        gpio: u8,
        device_index: usize,
        port: String,
    },
}

impl CircuitGraph {
    /// Validate the circuit graph with the default RP2040 GPIO count (30).
    pub fn validate(&self) -> Result<(), Vec<ValidationError>> {
        self.validate_with_gpio_count(crate::compile::RP2040_GPIO_COUNT)
    }

    /// Validate the circuit graph with an explicit GPIO count.
    ///
    /// Each error is reported at most once (deduplicated per GPIO or per port).
    ///
    /// Checks:
    /// - No exact duplicate connections
    /// - GPIO numbers are in `0..gpio_count`
    /// - `device_index` values are within bounds
    /// - Port names exist on the corresponding device type
    /// - No two Output-direction ports drive the same GPIO pin
    /// - No single device port is connected to multiple GPIO pins
    pub fn validate_with_gpio_count(&self, gpio_count: usize) -> Result<(), Vec<ValidationError>> {
        use std::collections::HashSet;
        let mut errors = Vec::new();

        // Exact duplicate detection: same (gpio, device_index, port)
        let mut seen_connections: HashSet<(u8, usize, &str)> = HashSet::new();
        for conn in &self.connections {
            let key = (conn.gpio, conn.device_index, conn.port.as_str());
            if !seen_connections.insert(key) {
                // Only report each duplicate once
                let dup_err = ValidationError::DuplicateConnection {
                    gpio: conn.gpio,
                    device_index: conn.device_index,
                    port: conn.port.clone(),
                };
                if !errors.contains(&dup_err) {
                    errors.push(dup_err);
                }
            }
        }

        // Per-connection structural checks (deduplicated)
        let mut gpio_oor_reported: HashSet<u8> = HashSet::new();
        let mut dev_oor_reported: HashSet<usize> = HashSet::new();
        let mut port_nf_reported: HashSet<(usize, String)> = HashSet::new();
        for conn in &self.connections {
            if (conn.gpio as usize) >= gpio_count && gpio_oor_reported.insert(conn.gpio) {
                errors.push(ValidationError::GpioOutOfRange { gpio: conn.gpio });
            }
            if conn.device_index >= self.devices.len() {
                if dev_oor_reported.insert(conn.device_index) {
                    errors.push(ValidationError::DeviceIndexOutOfRange {
                        device_index: conn.device_index,
                    });
                }
                // Skip port check — device doesn't exist
                continue;
            }
            let device = &self.devices[conn.device_index];
            if device.device_type.find_port(&conn.port).is_none() {
                let key = (conn.device_index, conn.port.clone());
                if port_nf_reported.insert(key) {
                    errors.push(ValidationError::PortNotFound {
                        device_index: conn.device_index,
                        port: conn.port.clone(),
                    });
                }
            }
        }

        // Driver conflict: at most one Output port per GPIO (deduplicated per GPIO)
        let mut conflict_reported: HashSet<u8> = HashSet::new();
        for i in 0..self.connections.len() {
            let ci = &self.connections[i];
            if (ci.gpio as usize) >= gpio_count || ci.device_index >= self.devices.len() {
                continue;
            }
            if conflict_reported.contains(&ci.gpio) {
                continue;
            }
            let di = &self.devices[ci.device_index];
            let is_output_i = di
                .device_type
                .find_port(&ci.port)
                .is_some_and(|(_, p)| p.direction == PortDirection::Output);
            if !is_output_i {
                continue;
            }
            for j in (i + 1)..self.connections.len() {
                let cj = &self.connections[j];
                if cj.gpio != ci.gpio
                    || (cj.gpio as usize) >= gpio_count
                    || cj.device_index >= self.devices.len()
                {
                    continue;
                }
                // Skip exact duplicates (already caught above)
                if cj.device_index == ci.device_index && cj.port == ci.port {
                    continue;
                }
                let dj = &self.devices[cj.device_index];
                let is_output_j = dj
                    .device_type
                    .find_port(&cj.port)
                    .is_some_and(|(_, p)| p.direction == PortDirection::Output);
                if is_output_j {
                    errors.push(ValidationError::DriverConflict { gpio: ci.gpio });
                    conflict_reported.insert(ci.gpio);
                    break;
                }
            }
        }

        // Duplicate port connection: same (device_index, port) on different GPIOs
        // Deduplicated per (device_index, port) pair.
        // Only checks valid ports (skip nonexistent ports — already caught by PortNotFound).
        let mut dup_port_reported: HashSet<(usize, &str)> = HashSet::new();
        for i in 0..self.connections.len() {
            let ci = &self.connections[i];
            if ci.device_index >= self.devices.len() {
                continue;
            }
            // Skip if port doesn't exist on this device type
            if self.devices[ci.device_index]
                .device_type
                .find_port(&ci.port)
                .is_none()
            {
                continue;
            }
            let key = (ci.device_index, ci.port.as_str());
            if dup_port_reported.contains(&key) {
                continue;
            }
            for j in (i + 1)..self.connections.len() {
                let cj = &self.connections[j];
                if cj.device_index == ci.device_index && cj.port == ci.port && cj.gpio != ci.gpio {
                    errors.push(ValidationError::DuplicatePortConnection {
                        device_index: ci.device_index,
                        port: ci.port.clone(),
                    });
                    dup_port_reported.insert(key);
                    break;
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    // --- Valid graphs ---

    #[test]
    fn empty_graph_is_valid() {
        let g = CircuitGraph::default();
        assert!(g.validate().is_ok());
    }

    #[test]
    fn single_led_valid() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "anode")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn single_button_valid() {
        let g = CircuitGraph {
            devices: vec![button("BTN1")],
            connections: vec![conn(15, 0, "out")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn led_and_button_on_different_pins() {
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn two_leds_on_same_gpio_valid() {
        // Multiple Input-direction devices on the same GPIO is allowed (fan-out).
        let g = CircuitGraph {
            devices: vec![led("LED1"), led("LED2")],
            connections: vec![conn(25, 0, "anode"), conn(25, 1, "anode")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn device_with_no_connections_valid() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![],
        };
        assert!(g.validate().is_ok());
    }

    // --- GPIO out of range ---

    #[test]
    fn gpio_30_out_of_range() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(30, 0, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::GpioOutOfRange { gpio: 30 }));
    }

    #[test]
    fn gpio_255_out_of_range() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(255, 0, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::GpioOutOfRange { gpio: 255 }));
    }

    // --- Device index out of range ---

    #[test]
    fn device_index_out_of_range() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 5, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DeviceIndexOutOfRange { device_index: 5 }));
    }

    // --- Port not found ---

    #[test]
    fn port_not_found_wrong_name() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "cathode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::PortNotFound {
            device_index: 0,
            port: "cathode".to_string(),
        }));
    }

    #[test]
    fn port_not_found_wrong_device_type() {
        // LED has "anode", not "out"
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "out")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::PortNotFound {
            device_index: 0,
            port: "out".to_string(),
        }));
    }

    // --- Driver conflict ---

    #[test]
    fn driver_conflict_two_buttons_same_gpio() {
        let g = CircuitGraph {
            devices: vec![button("BTN1"), button("BTN2")],
            connections: vec![conn(15, 0, "out"), conn(15, 1, "out")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DriverConflict { gpio: 15 }));
    }

    #[test]
    fn led_and_button_same_gpio_no_driver_conflict() {
        // LED is Input, button is Output — no driver conflict.
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(15, 0, "anode"), conn(15, 1, "out")],
        };
        assert!(g.validate().is_ok());
    }

    // --- Duplicate port connection ---

    #[test]
    fn duplicate_port_connection() {
        // Same device port connected to two different GPIOs.
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "anode"), conn(26, 0, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DuplicatePortConnection {
            device_index: 0,
            port: "anode".to_string(),
        }));
    }

    // --- Exact duplicate connection ---

    #[test]
    fn exact_duplicate_connection() {
        let g = CircuitGraph {
            devices: vec![button("BTN1")],
            connections: vec![conn(15, 0, "out"), conn(15, 0, "out")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DuplicateConnection {
            gpio: 15,
            device_index: 0,
            port: "out".to_string(),
        }));
        // Must NOT produce DriverConflict for exact duplicates
        assert!(!errs
            .iter()
            .any(|e| matches!(e, ValidationError::DriverConflict { .. })));
    }

    #[test]
    fn exact_duplicate_reported_once() {
        // Three identical connections → one DuplicateConnection error
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![
                conn(25, 0, "anode"),
                conn(25, 0, "anode"),
                conn(25, 0, "anode"),
            ],
        };
        let errs = g.validate().unwrap_err();
        let dup_count = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::DuplicateConnection { .. }))
            .count();
        assert_eq!(dup_count, 1);
    }

    // --- Driver conflict deduplication ---

    #[test]
    fn three_way_driver_conflict_reported_once() {
        let g = CircuitGraph {
            devices: vec![button("B1"), button("B2"), button("B3")],
            connections: vec![conn(15, 0, "out"), conn(15, 1, "out"), conn(15, 2, "out")],
        };
        let errs = g.validate().unwrap_err();
        let conflict_count = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::DriverConflict { .. }))
            .count();
        assert_eq!(conflict_count, 1);
    }

    // --- Invalid port not reported as duplicate ---

    #[test]
    fn invalid_port_not_reported_as_duplicate() {
        // Two connections with a nonexistent port: only PortNotFound, not DuplicatePortConnection.
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(25, 0, "bogus"), conn(26, 0, "bogus")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::PortNotFound {
            device_index: 0,
            port: "bogus".to_string(),
        }));
        assert!(!errs
            .iter()
            .any(|e| matches!(e, ValidationError::DuplicatePortConnection { .. })));
    }

    // --- Structural errors deduplicated ---

    #[test]
    fn duplicate_bad_connections_report_once() {
        // Same bad connection twice → each structural error reported once.
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(30, 5, "anode"), conn(30, 5, "anode")],
        };
        let errs = g.validate().unwrap_err();
        let gpio_oor = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::GpioOutOfRange { .. }))
            .count();
        let dev_oor = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::DeviceIndexOutOfRange { .. }))
            .count();
        assert_eq!(gpio_oor, 1);
        assert_eq!(dev_oor, 1);
    }

    // --- Multiple errors ---

    #[test]
    fn multiple_errors_reported() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![
                conn(30, 0, "anode"), // GpioOutOfRange
                conn(25, 5, "anode"), // DeviceIndexOutOfRange
                conn(25, 0, "bogus"), // PortNotFound
            ],
        };
        let errs = g.validate().unwrap_err();
        assert_eq!(errs.len(), 3);
    }

    // --- Serde round-trip ---

    #[test]
    fn serde_json_roundtrip() {
        let g = CircuitGraph {
            devices: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        let json = serde_json::to_string(&g).unwrap();
        let g2: CircuitGraph = serde_json::from_str(&json).unwrap();
        assert_eq!(g.devices.len(), g2.devices.len());
        assert_eq!(g.connections.len(), g2.connections.len());
        assert_eq!(g2.devices[0].label, "LED1");
        assert_eq!(g2.connections[1].gpio, 15);
    }

    #[test]
    fn gpio_boundary_29_valid() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(29, 0, "anode")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn gpio_boundary_0_valid() {
        let g = CircuitGraph {
            devices: vec![led("LED1")],
            connections: vec![conn(0, 0, "anode")],
        };
        assert!(g.validate().is_ok());
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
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
        prop_oneof![
            Just("anode".to_string()),
            Just("out".to_string()),
            Just("bogus".to_string()),
        ]
    }

    fn arb_connection(max_device: usize) -> impl Strategy<Value = Connection> {
        (0..32u8, 0..max_device.max(1) + 1, arb_port_name()).prop_map(
            |(gpio, device_index, port)| Connection {
                gpio,
                device_index,
                port,
            },
        )
    }

    fn arb_circuit_graph() -> impl Strategy<Value = CircuitGraph> {
        proptest::collection::vec(arb_device_instance(), 0..6).prop_flat_map(|devices| {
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
        fn validate_never_panics(g in arb_circuit_graph()) {
            // validate() must not panic on any input
            let _ = g.validate();
        }

        #[test]
        fn validate_permutation_invariant(g in arb_circuit_graph()) {
            use std::collections::HashSet;
            // Reverse connections and validate — accept/reject must be the same,
            // and the set of error variants must match.
            let result1 = g.validate();
            let mut reversed = g.clone();
            reversed.connections.reverse();
            let result2 = reversed.validate();

            match (&result1, &result2) {
                (Ok(()), Ok(())) => {} // both accept
                (Err(e1), Err(e2)) => {
                    // Same set of errors (order may differ)
                    let set1: HashSet<_> = e1.iter().collect();
                    let set2: HashSet<_> = e2.iter().collect();
                    prop_assert_eq!(set1, set2);
                }
                _ => {
                    prop_assert!(false, "accept/reject mismatch on connection reorder");
                }
            }
        }
    }
}
