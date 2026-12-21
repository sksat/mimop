// Bus snapshots historically contain only the unsupported reason.
#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(transparent)]
pub struct BusAttention {
    #[serde(skip)]
    pending: bool,
    unsupported: Option<String>,
    #[serde(skip)]
    op_limits: Vec<(String, String)>,
}

impl<'de> serde::Deserialize<'de> for BusAttention {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut attention = Self::default();
        if let Some(reason) = Option::<String>::deserialize(deserializer)? {
            attention.set_unsupported(reason);
        }
        Ok(attention)
    }
}

impl BusAttention {
    /// The IRQ boundary pays one field test for both slots.
    #[inline]
    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn set_unsupported(&mut self, reason: String) {
        self.unsupported = Some(reason);
        self.pending = true;
    }

    pub fn set_unsupported_if_absent(&mut self, reason: impl FnOnce() -> String) {
        if !self.has_unsupported() {
            self.set_unsupported(reason());
        }
    }

    pub fn unsupported(&self) -> Option<&str> {
        self.unsupported.as_deref()
    }

    pub fn has_unsupported(&self) -> bool {
        self.unsupported.is_some()
    }

    pub fn take_unsupported(&mut self) -> Option<String> {
        self.pending = self.has_op_limits();
        self.unsupported.take()
    }

    pub fn push_op_limit(&mut self, violation: (String, String)) {
        self.op_limits.push(violation);
        self.pending = true;
    }

    pub fn extend_op_limits(&mut self, violations: Vec<(String, String)>) {
        if !violations.is_empty() {
            self.op_limits.extend(violations);
            self.pending = true;
        }
    }

    pub fn has_op_limits(&self) -> bool {
        !self.op_limits.is_empty()
    }

    pub fn take_op_limits(&mut self) -> Vec<(String, String)> {
        self.pending = self.has_unsupported();
        std::mem::take(&mut self.op_limits)
    }
}

#[cfg(test)]
mod tests {
    use super::BusAttention;

    #[test]
    fn unsupported_replaces_previous_reason() {
        let mut bus = BusAttention::default();
        assert!(!bus.pending());
        bus.set_unsupported("first".into());
        assert!(bus.pending());
        bus.set_unsupported("last".into());
        bus.set_unsupported_if_absent(|| unreachable!());
        assert_eq!(bus.unsupported(), Some("last"));
        assert!(bus.take_op_limits().is_empty());
        assert!(bus.pending());
        assert_eq!(bus.take_unsupported().as_deref(), Some("last"));
        assert_eq!(bus.unsupported(), None);
        assert!(!bus.pending());
    }

    #[test]
    fn both_slots_must_drain_in_either_order() {
        let mut bus = BusAttention::default();
        bus.extend_op_limits(vec![]);
        assert!(!bus.pending());
        let limit = |n: u32| ("limit".into(), n.to_string());
        bus.push_op_limit(limit(1));
        assert!(bus.pending());
        bus.extend_op_limits(vec![limit(2), limit(3)]);
        bus.set_unsupported("reason".into());
        assert!(bus.take_unsupported().is_some());
        assert!(bus.pending());
        assert_eq!(bus.take_op_limits(), [limit(1), limit(2), limit(3)]);
        assert!(!bus.pending());
        bus.extend_op_limits(vec![limit(4)]);
        assert!(bus.pending());
        bus.set_unsupported_if_absent(|| "reason".into());
        assert_eq!(bus.take_op_limits(), [limit(4)]);
        assert!(bus.pending());
        assert!(bus.take_unsupported().is_some());
        assert!(!bus.pending());
    }
}
