/// Type of external component that can be connected to GPIO pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComponentType {
    /// LED: observes a GPIO pin output level. Single input port "anode".
    Led,
    /// Push button: drives a GPIO pin input level. Single output port "out".
    PushButton,
}

/// Direction of a component port relative to the component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortDirection {
    /// Component reads from this port (e.g., LED anode observes GPIO output).
    Input,
    /// Component drives this port (e.g., button output drives GPIO input).
    Output,
}

/// Static definition of a component port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortDef {
    pub name: &'static str,
    pub direction: PortDirection,
}

impl ComponentType {
    /// Port definitions of this component type. A port's position in this slice
    /// is the `port_index` used by the compiled connection table.
    pub fn ports(self) -> &'static [PortDef] {
        match self {
            ComponentType::Led => &[PortDef {
                name: "anode",
                direction: PortDirection::Input,
            }],
            ComponentType::PushButton => &[PortDef {
                name: "out",
                direction: PortDirection::Output,
            }],
        }
    }

    /// Look up a port by name. Returns (index, PortDef) if found.
    pub fn find_port(self, name: &str) -> Option<(u8, &'static PortDef)> {
        self.ports()
            .iter()
            .enumerate()
            .find(|(_, p)| p.name == name)
            .map(|(i, p)| (i as u8, p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn led_has_one_input_port() {
        let ports = ComponentType::Led.ports();
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].name, "anode");
        assert_eq!(ports[0].direction, PortDirection::Input);
    }

    #[test]
    fn push_button_has_one_output_port() {
        let ports = ComponentType::PushButton.ports();
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].name, "out");
        assert_eq!(ports[0].direction, PortDirection::Output);
    }

    #[test]
    fn find_port_by_name() {
        assert!(ComponentType::Led.find_port("anode").is_some());
        assert!(ComponentType::Led.find_port("out").is_none());
        assert!(ComponentType::PushButton.find_port("out").is_some());
        assert!(ComponentType::PushButton.find_port("anode").is_none());
    }

    #[test]
    fn find_port_returns_correct_index() {
        let (idx, _) = ComponentType::Led.find_port("anode").unwrap();
        assert_eq!(idx, 0);
        let (idx, _) = ComponentType::PushButton.find_port("out").unwrap();
        assert_eq!(idx, 0);
    }
}
