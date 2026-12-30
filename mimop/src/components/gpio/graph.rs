use crate::components::gpio::component::{ComponentType, PortDirection};

/// A component instance placed in the circuit.
///
/// The component's identity within a [`GpioWiring`] is its index in the
/// `components` Vec.
#[derive(Debug, Clone)]
pub struct ComponentInstance {
    pub component_type: ComponentType,
    pub label: String,
}

/// A connection between a GPIO pin and a component port.
#[derive(Debug, Clone)]
pub struct Connection {
    /// GPIO pin number (0-29).
    pub gpio: u8,
    /// Index into [`GpioWiring::components`].
    pub component_index: usize,
    /// Port name on the component (must match a [`PortDef`](crate::components::gpio::component::PortDef) name).
    pub port: String,
}

/// User-defined external circuit graph (backend-normalized form).
///
/// The frontend/editor may use stable IDs for components; this struct uses
/// Vec indices as component identity.  It is validated and then compiled
/// into a [`GpioConnectionTable`](crate::components::gpio::compile::GpioConnectionTable) for
/// efficient runtime use.
#[derive(Debug, Clone, Default)]
pub struct GpioWiring {
    pub components: Vec<ComponentInstance>,
    pub connections: Vec<Connection>,
}

/// Validation error for a [`GpioWiring`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ValidationError {
    /// GPIO pin number is outside the valid range for this SoC.
    GpioOutOfRange { gpio: u8 },
    /// `component_index` refers to a non-existent component.
    ComponentIndexOutOfRange { component_index: usize },
    /// The named port does not exist on the component type.
    PortNotFound {
        component_index: usize,
        port: String,
    },
    /// Multiple Output-direction components are connected to the same GPIO pin.
    DriverConflict { gpio: u8 },
    /// The same component port is connected to more than one GPIO pin.
    DuplicatePortConnection {
        component_index: usize,
        port: String,
    },
    /// Exact duplicate connection (same gpio, component_index, port).
    DuplicateConnection {
        gpio: u8,
        component_index: usize,
        port: String,
    },
}

impl GpioWiring {
    /// Validate the circuit graph with the default GPIO count (30).
    pub fn validate(&self) -> Result<(), Vec<ValidationError>> {
        self.validate_with_gpio_count(crate::components::gpio::compile::DEFAULT_GPIO_COUNT)
    }

    /// Validate the circuit graph with an explicit GPIO count.
    ///
    /// Each error is reported at most once (deduplicated per GPIO or per port).
    ///
    /// Checks:
    /// - No exact duplicate connections
    /// - GPIO numbers are in `0..gpio_count`
    /// - `component_index` values are within bounds
    /// - Port names exist on the corresponding component type
    /// - No two Output-direction ports drive the same GPIO pin
    /// - No single component port is connected to multiple GPIO pins
    pub fn validate_with_gpio_count(&self, gpio_count: usize) -> Result<(), Vec<ValidationError>> {
        use std::collections::HashSet;
        let mut errors = Vec::new();

        let mut seen_connections: HashSet<(u8, usize, &str)> = HashSet::new();
        for conn in &self.connections {
            let key = (conn.gpio, conn.component_index, conn.port.as_str());
            if !seen_connections.insert(key) {
                let dup_err = ValidationError::DuplicateConnection {
                    gpio: conn.gpio,
                    component_index: conn.component_index,
                    port: conn.port.clone(),
                };
                if !errors.contains(&dup_err) {
                    errors.push(dup_err);
                }
            }
        }

        let mut gpio_oor_reported: HashSet<u8> = HashSet::new();
        let mut dev_oor_reported: HashSet<usize> = HashSet::new();
        let mut port_nf_reported: HashSet<(usize, String)> = HashSet::new();
        for conn in &self.connections {
            if (conn.gpio as usize) >= gpio_count && gpio_oor_reported.insert(conn.gpio) {
                errors.push(ValidationError::GpioOutOfRange { gpio: conn.gpio });
            }
            if conn.component_index >= self.components.len() {
                if dev_oor_reported.insert(conn.component_index) {
                    errors.push(ValidationError::ComponentIndexOutOfRange {
                        component_index: conn.component_index,
                    });
                }
                // Skip port check — component doesn't exist
                continue;
            }
            let component = &self.components[conn.component_index];
            if component.component_type.find_port(&conn.port).is_none() {
                let key = (conn.component_index, conn.port.clone());
                if port_nf_reported.insert(key) {
                    errors.push(ValidationError::PortNotFound {
                        component_index: conn.component_index,
                        port: conn.port.clone(),
                    });
                }
            }
        }

        // Driver conflict: at most one Output port per GPIO, reported once per GPIO.
        let mut conflict_reported: HashSet<u8> = HashSet::new();
        for i in 0..self.connections.len() {
            let ci = &self.connections[i];
            if (ci.gpio as usize) >= gpio_count || ci.component_index >= self.components.len() {
                continue;
            }
            if conflict_reported.contains(&ci.gpio) {
                continue;
            }
            let di = &self.components[ci.component_index];
            let is_output_i = di
                .component_type
                .find_port(&ci.port)
                .is_some_and(|(_, p)| p.direction == PortDirection::Output);
            if !is_output_i {
                continue;
            }
            for cj in &self.connections[i + 1..] {
                if cj.gpio != ci.gpio
                    || (cj.gpio as usize) >= gpio_count
                    || cj.component_index >= self.components.len()
                {
                    continue;
                }
                // Skip exact duplicates (already caught above)
                if cj.component_index == ci.component_index && cj.port == ci.port {
                    continue;
                }
                let dj = &self.components[cj.component_index];
                let is_output_j = dj
                    .component_type
                    .find_port(&cj.port)
                    .is_some_and(|(_, p)| p.direction == PortDirection::Output);
                if is_output_j {
                    errors.push(ValidationError::DriverConflict { gpio: ci.gpio });
                    conflict_reported.insert(ci.gpio);
                    break;
                }
            }
        }

        // Same (component_index, port) on different GPIOs, reported once per pair.
        // Nonexistent ports are skipped: PortNotFound already reports them.
        let mut dup_port_reported: HashSet<(usize, &str)> = HashSet::new();
        for i in 0..self.connections.len() {
            let ci = &self.connections[i];
            if ci.component_index >= self.components.len() {
                continue;
            }
            if self.components[ci.component_index]
                .component_type
                .find_port(&ci.port)
                .is_none()
            {
                continue;
            }
            let key = (ci.component_index, ci.port.as_str());
            if dup_port_reported.contains(&key) {
                continue;
            }
            for cj in &self.connections[i + 1..] {
                if cj.component_index == ci.component_index
                    && cj.port == ci.port
                    && cj.gpio != ci.gpio
                {
                    errors.push(ValidationError::DuplicatePortConnection {
                        component_index: ci.component_index,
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

    #[test]
    fn empty_graph_is_valid() {
        let g = GpioWiring::default();
        assert!(g.validate().is_ok());
    }

    #[test]
    fn single_led_valid() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(25, 0, "anode")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn single_button_valid() {
        let g = GpioWiring {
            components: vec![button("BTN1")],
            connections: vec![conn(15, 0, "out")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn led_and_button_on_different_pins() {
        let g = GpioWiring {
            components: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(25, 0, "anode"), conn(15, 1, "out")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn two_leds_on_same_gpio_valid() {
        // Multiple Input-direction components on the same GPIO is allowed (fan-out).
        let g = GpioWiring {
            components: vec![led("LED1"), led("LED2")],
            connections: vec![conn(25, 0, "anode"), conn(25, 1, "anode")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn component_with_no_connections_valid() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn gpio_30_out_of_range() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(30, 0, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::GpioOutOfRange { gpio: 30 }));
    }

    #[test]
    fn gpio_255_out_of_range() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(255, 0, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::GpioOutOfRange { gpio: 255 }));
    }

    #[test]
    fn component_index_out_of_range() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(25, 5, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::ComponentIndexOutOfRange { component_index: 5 }));
    }

    #[test]
    fn port_not_found_wrong_name() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(25, 0, "cathode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::PortNotFound {
            component_index: 0,
            port: "cathode".to_string(),
        }));
    }

    #[test]
    fn port_not_found_wrong_component_type() {
        // LED has "anode", not "out"
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(25, 0, "out")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::PortNotFound {
            component_index: 0,
            port: "out".to_string(),
        }));
    }

    #[test]
    fn driver_conflict_two_buttons_same_gpio() {
        let g = GpioWiring {
            components: vec![button("BTN1"), button("BTN2")],
            connections: vec![conn(15, 0, "out"), conn(15, 1, "out")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DriverConflict { gpio: 15 }));
    }

    #[test]
    fn led_and_button_same_gpio_no_driver_conflict() {
        // LED is Input, button is Output — no driver conflict.
        let g = GpioWiring {
            components: vec![led("LED1"), button("BTN1")],
            connections: vec![conn(15, 0, "anode"), conn(15, 1, "out")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn duplicate_port_connection() {
        // Same component port connected to two different GPIOs.
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(25, 0, "anode"), conn(26, 0, "anode")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DuplicatePortConnection {
            component_index: 0,
            port: "anode".to_string(),
        }));
    }

    #[test]
    fn exact_duplicate_connection() {
        let g = GpioWiring {
            components: vec![button("BTN1")],
            connections: vec![conn(15, 0, "out"), conn(15, 0, "out")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::DuplicateConnection {
            gpio: 15,
            component_index: 0,
            port: "out".to_string(),
        }));
        // Must NOT produce DriverConflict for exact duplicates
        assert!(
            !errs
                .iter()
                .any(|e| matches!(e, ValidationError::DriverConflict { .. }))
        );
    }

    #[test]
    fn exact_duplicate_reported_once() {
        // Three identical connections → one DuplicateConnection error
        let g = GpioWiring {
            components: vec![led("LED1")],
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

    #[test]
    fn three_way_driver_conflict_reported_once() {
        let g = GpioWiring {
            components: vec![button("B1"), button("B2"), button("B3")],
            connections: vec![conn(15, 0, "out"), conn(15, 1, "out"), conn(15, 2, "out")],
        };
        let errs = g.validate().unwrap_err();
        let conflict_count = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::DriverConflict { .. }))
            .count();
        assert_eq!(conflict_count, 1);
    }

    #[test]
    fn invalid_port_not_reported_as_duplicate() {
        // Two connections with a nonexistent port: only PortNotFound, not DuplicatePortConnection.
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(25, 0, "bogus"), conn(26, 0, "bogus")],
        };
        let errs = g.validate().unwrap_err();
        assert!(errs.contains(&ValidationError::PortNotFound {
            component_index: 0,
            port: "bogus".to_string(),
        }));
        assert!(
            !errs
                .iter()
                .any(|e| matches!(e, ValidationError::DuplicatePortConnection { .. }))
        );
    }

    #[test]
    fn duplicate_bad_connections_report_once() {
        // Same bad connection twice → each structural error reported once.
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(30, 5, "anode"), conn(30, 5, "anode")],
        };
        let errs = g.validate().unwrap_err();
        let gpio_oor = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::GpioOutOfRange { .. }))
            .count();
        let dev_oor = errs
            .iter()
            .filter(|e| matches!(e, ValidationError::ComponentIndexOutOfRange { .. }))
            .count();
        assert_eq!(gpio_oor, 1);
        assert_eq!(dev_oor, 1);
    }

    #[test]
    fn multiple_errors_reported() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![
                conn(30, 0, "anode"), // GpioOutOfRange
                conn(25, 5, "anode"), // ComponentIndexOutOfRange
                conn(25, 0, "bogus"), // PortNotFound
            ],
        };
        let errs = g.validate().unwrap_err();
        assert_eq!(errs.len(), 3);
    }

    #[test]
    fn component_spec_roundtrip() {
        use crate::components::component::ComponentSpec;
        for text in [
            "led,pin=GP25,name=LED1",
            "button,pin=GP15,name=BTN1,active=high",
        ] {
            let spec = text.parse::<ComponentSpec>().unwrap();
            assert_eq!(spec.to_string(), text);
            assert_eq!(spec.to_string().parse::<ComponentSpec>().unwrap(), spec);
        }
    }

    #[test]
    fn gpio_boundary_29_valid() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(29, 0, "anode")],
        };
        assert!(g.validate().is_ok());
    }

    #[test]
    fn gpio_boundary_0_valid() {
        let g = GpioWiring {
            components: vec![led("LED1")],
            connections: vec![conn(0, 0, "anode")],
        };
        assert!(g.validate().is_ok());
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    fn arb_component_type() -> impl Strategy<Value = ComponentType> {
        prop_oneof![Just(ComponentType::Led), Just(ComponentType::PushButton),]
    }

    fn arb_component_instance() -> impl Strategy<Value = ComponentInstance> {
        (arb_component_type(), "[a-zA-Z0-9]{1,8}").prop_map(|(dt, label)| ComponentInstance {
            component_type: dt,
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

    fn arb_connection(max_component: usize) -> impl Strategy<Value = Connection> {
        (0..32u8, 0..max_component.max(1) + 1, arb_port_name()).prop_map(
            |(gpio, component_index, port)| Connection {
                gpio,
                component_index,
                port,
            },
        )
    }

    fn arb_circuit_graph() -> impl Strategy<Value = GpioWiring> {
        proptest::collection::vec(arb_component_instance(), 0..6).prop_flat_map(|components| {
            let n = components.len();
            (
                Just(components),
                proptest::collection::vec(arb_connection(n), 0..8),
            )
                .prop_map(|(components, connections)| GpioWiring {
                    components,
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
                (Ok(()), Ok(())) => {}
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
