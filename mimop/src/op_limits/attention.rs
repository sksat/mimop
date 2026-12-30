/// Bus events awaiting the next instruction or IRQ boundary.
/// Fields are private so every mutation preserves
/// `pending == (unsupported.is_some() || !op_limits.is_empty())`.
///
/// Only the unsupported reason is serialized. Queued violations are transient,
/// and the SoC saves recorded warnings separately. Deserialization re-derives
/// the flag via [`Self::set_unsupported`].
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

    /// Give the latest halt reason precedence.
    pub fn set_unsupported(&mut self, reason: String) {
        self.unsupported = Some(reason);
        self.pending = true;
    }

    /// Preserve the first halt reason and avoid formatting a replacement.
    pub fn set_unsupported_if_absent(&mut self, reason: impl FnOnce() -> String) {
        if !self.has_unsupported() {
            self.set_unsupported(reason());
        }
    }

    /// Inspect the halt reason without acknowledging it.
    pub fn unsupported(&self) -> Option<&str> {
        self.unsupported.as_deref()
    }

    /// Whether a halt is pending independently of limit violations.
    pub fn has_unsupported(&self) -> bool {
        self.unsupported.is_some()
    }

    /// Acknowledge the halt while leaving any violations pending.
    pub fn take_unsupported(&mut self) -> Option<String> {
        self.pending = self.has_op_limits();
        self.unsupported.take()
    }

    /// Defer a violation to the boundary for policy handling.
    pub fn push_op_limit(&mut self, violation: (String, String)) {
        self.op_limits.push(violation);
        self.pending = true;
    }

    /// Queue a batch in reporting order for the boundary.
    pub fn extend_op_limits(&mut self, violations: Vec<(String, String)>) {
        if !violations.is_empty() {
            self.op_limits.extend(violations);
            self.pending = true;
        }
    }

    /// Whether the boundary needs to apply the operating-limit policy.
    pub fn has_op_limits(&self) -> bool {
        !self.op_limits.is_empty()
    }

    /// Drain violations for policy handling without acknowledging a halt.
    pub fn take_op_limits(&mut self) -> Vec<(String, String)> {
        self.pending = self.has_unsupported();
        std::mem::take(&mut self.op_limits)
    }
}

#[cfg(test)]
mod tests {
    use super::BusAttention;

    fn round_trip(bus: &BusAttention) -> BusAttention {
        postcard::from_bytes(&postcard::to_allocvec(bus).unwrap()).unwrap()
    }

    #[test]
    fn pending_bus_halt_round_trips() {
        let mut bus = BusAttention::default();
        bus.set_unsupported("reason".into());
        let restored = round_trip(&bus);
        assert_eq!(restored.unsupported(), Some("reason"));
        assert!(restored.pending());
    }

    #[test]
    fn absent_bus_halt_round_trips() {
        let mut bus = BusAttention::default();
        bus.push_op_limit(("limit".into(), "details".into()));
        let restored = round_trip(&bus);
        assert_eq!(restored.unsupported(), None);
        assert!(!restored.pending());
    }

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
