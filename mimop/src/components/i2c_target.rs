//! Transaction-level I2C targets. EEPROM write latency is omitted.
//! EEPROM pages program on STOP. Block-select address bits (24C04/08/16)
//! are unsupported, so a one-byte word address covers at most 256 bytes.
use serde::{Deserialize, Serialize};

pub trait I2cTarget:
    crate::components::external::Component + crate::components::external::CloneI2c
{
    fn address(&self) -> u8;
    /// Extra RP peripheral clock cycles before the next data byte.
    fn stretch_cycles(&mut self) -> u32 {
        0
    }
    /// Whether the target takes part in general calls (writes to address 0).
    fn accepts_general_call(&self) -> bool {
        false
    }
    fn start(&mut self);
    fn write(&mut self, byte: u8) -> bool;
    fn read(&mut self) -> u8;
    fn read_ack(&mut self, _master_ack: bool) {}
    fn stop(&mut self);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum I2cComponent {
    /// Big-endian word address. Only writes wrap within a page.
    Eeprom24 {
        address: u8,
        memory: Vec<u8>,
        page_size: usize,
        address_bytes: u8,
        pointer: usize,
        remaining: u8,
        pending: Option<(usize, Vec<u8>)>,
    },
    /// First write selects a register. Data accesses increment modulo 256.
    RegisterFile {
        address: u8,
        #[serde(with = "registers")]
        regs: Box<[u8; 256]>,
        pointer: u8,
        selecting: bool,
    },
    Custom(Box<dyn I2cTarget>),
}
mod registers {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    pub fn serialize<S: Serializer>(a: &[u8; 256], s: S) -> Result<S::Ok, S::Error> {
        a.as_slice().serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Box<[u8; 256]>, D::Error> {
        Vec::<u8>::deserialize(d)?
            .into_boxed_slice()
            .try_into()
            .map_err(|_| serde::de::Error::custom("expected 256 registers"))
    }
}
fn valid_geometry(size: usize, page_size: usize, address_bytes: u8) -> bool {
    (1..=2).contains(&address_bytes)
        && page_size > 0
        && size > 0
        && size.is_multiple_of(page_size)
        && size <= 1 << (8 * address_bytes)
}
impl I2cComponent {
    pub(crate) fn matches_wiring(
        &self,
        spec: &crate::bus_component::BusComponentSpec,
        matches: impl FnOnce(crate::bus_component::BusComponentSpec) -> bool,
    ) -> bool {
        use crate::bus_component::BusComponentModel::*;
        if spec.address != Some(self.address()) {
            return false;
        }
        match self {
            Self::Custom(t) => matches(crate::components::bus_wiring::declaration(
                t.as_ref(),
                spec.address,
            )),
            Self::RegisterFile { .. } => spec.model == I2cRegisterFile,
            Self::Eeprom24 {
                memory,
                page_size,
                address_bytes,
                ..
            } => {
                matches!(spec.model,I2cEeprom(part) if memory.len()==part.size() && *page_size==part.page_size() && *address_bytes==part.address_bytes())
            }
        }
    }

    pub fn eeprom24(address: u8, size: usize, page_size: usize, address_bytes: u8) -> Self {
        assert!(address < 128 && valid_geometry(size, page_size, address_bytes));
        Self::Eeprom24 {
            address,
            memory: vec![255; size],
            page_size,
            address_bytes,
            pointer: 0,
            remaining: address_bytes,
            pending: None,
        }
    }
    pub fn register_file(address: u8) -> Self {
        assert!(address < 128);
        Self::RegisterFile {
            address,
            regs: Box::new([0; 256]),
            pointer: 0,
            selecting: true,
        }
    }
}
impl I2cComponent {
    pub fn address(&self) -> u8 {
        match self {
            Self::Custom(t) => t.address(),
            Self::Eeprom24 { address, .. } | Self::RegisterFile { address, .. } => *address,
        }
    }
    pub fn start(&mut self) {
        match self {
            Self::Custom(t) => t.start(),
            Self::Eeprom24 {
                address_bytes,
                remaining,
                pending,
                ..
            } => {
                *pending = None;
                *remaining = *address_bytes;
            }
            Self::RegisterFile { selecting, .. } => *selecting = true,
        }
    }
    pub fn write(&mut self, byte: u8) -> bool {
        match self {
            Self::Custom(t) => return t.write(byte),
            Self::RegisterFile {
                regs,
                pointer,
                selecting,
                ..
            } => {
                if *selecting {
                    *pointer = byte;
                    *selecting = false
                } else {
                    regs[*pointer as usize] = byte;
                    *pointer = pointer.wrapping_add(1)
                }
            }
            Self::Eeprom24 {
                memory,
                page_size,
                pointer,
                address_bytes,
                remaining,
                pending,
                ..
            } => {
                if *remaining > 0 {
                    let high = if *remaining == *address_bytes {
                        0
                    } else {
                        *pointer << 8
                    };
                    *pointer = (high | byte as usize) % memory.len();
                    *remaining -= 1;
                } else {
                    let base = *pointer / *page_size * *page_size;
                    let (_, page) = pending
                        .get_or_insert_with(|| (base, memory[base..base + *page_size].to_vec()));
                    page[*pointer - base] = byte;
                    *pointer = base + (*pointer + 1) % *page_size;
                }
            }
        }
        true
    }
    pub fn read(&mut self) -> u8 {
        match self {
            Self::Custom(t) => t.read(),
            Self::RegisterFile { regs, pointer, .. } => {
                let v = regs[*pointer as usize];
                *pointer = pointer.wrapping_add(1);
                v
            }
            Self::Eeprom24 {
                memory, pointer, ..
            } => {
                let v = memory[*pointer];
                *pointer = (*pointer + 1) % memory.len();
                v
            }
        }
    }
    pub fn read_ack(&mut self, ack: bool) {
        if let Self::Custom(t) = self {
            t.read_ack(ack)
        }
    }
    pub fn stop(&mut self) {
        if let Self::Custom(t) = self {
            t.stop()
        }
        if let Self::Eeprom24 {
            memory, pending, ..
        } = self
            && let Some((base, page)) = pending.take()
        {
            memory[base..base + page.len()].copy_from_slice(&page);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct I2cRoute {
    pub scl: u16,
    pub sda: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct I2cLink {
    pub route: Option<I2cRoute>,
    pub linked: bool,
    pub ever_routed: bool,
}

/// Targets of the running transaction. The first two variants encode as the
/// `Option<usize>` of earlier saved states.
#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Selection {
    #[default]
    None,
    One(usize),
    GeneralCall,
}

/// Attachment order breaks ties for duplicate addresses.
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct I2cPort {
    components: Vec<I2cComponent>,
    // Parallel to components so callers can still borrow a slice of models.
    routes: Vec<I2cLink>,
    has_routes: bool,
    active: Selection,
}
impl I2cPort {
    pub fn attach(&mut self, d: I2cComponent) -> usize {
        self.add(d, None)
    }
    pub fn attach_routed(&mut self, d: I2cComponent, route: I2cRoute) -> usize {
        self.add(d, Some(route))
    }
    fn add(&mut self, d: I2cComponent, route: Option<I2cRoute>) -> usize {
        self.has_routes |= route.is_some();
        self.routes.push(I2cLink {
            route,
            linked: route.is_none(),
            ever_routed: route.is_none(),
        });
        self.components.push(d);
        self.components.len() - 1
    }
    pub fn routes(&self) -> &[I2cLink] {
        &self.routes
    }
    pub fn has_routes(&self) -> bool {
        self.has_routes
    }

    /// Losing either pad aborts the transaction even if reconnected before STOP.
    pub fn refresh_links(&mut self, mut f: impl FnMut(&I2cRoute) -> bool) {
        for link in &mut self.routes {
            if let Some(route) = &link.route {
                link.linked = f(route);
                link.ever_routed |= link.linked;
            }
        }
        if let Selection::One(i) = self.active
            && !self.routes[i].linked
        {
            self.active = Selection::None;
        }
    }

    pub fn components(&self) -> &[I2cComponent] {
        &self.components
    }
    pub fn component_mut(&mut self, i: usize) -> Option<&mut I2cComponent> {
        self.components.get_mut(i)
    }
    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }
    pub fn stretch_cycles(&mut self) -> u32 {
        match self.target() {
            Some(I2cComponent::Custom(t)) => t.stretch_cycles(),
            _ => 0,
        }
    }
    fn target(&mut self) -> Option<&mut I2cComponent> {
        match self.active {
            Selection::One(i) => self.components.get_mut(i),
            _ => None,
        }
    }
    fn selected(&mut self) -> impl Iterator<Item = &mut I2cComponent> {
        let active = self.active;
        self.components
            .iter_mut()
            .zip(&self.routes)
            .enumerate()
            .filter(move |(i, (d, link))| match active {
                Selection::None => false,
                Selection::One(one) => *i == one,
                Selection::GeneralCall => {
                    link.linked && matches!(d, I2cComponent::Custom(t) if t.accepts_general_call())
                }
            })
            .map(|(_, (d, _))| d)
    }
    #[inline]
    pub fn start(&mut self) {
        self.selected().for_each(I2cComponent::start);
        self.active = Selection::None;
    }
    pub fn address(&mut self, addr7: u8, read: bool) -> bool {
        self.active = self
            .components
            .iter()
            .zip(&self.routes)
            .position(|(d, link)| link.linked && d.address() == addr7)
            .map_or(Selection::None, Selection::One);
        if addr7 == 0 && !read && self.active == Selection::None {
            self.active = Selection::GeneralCall;
        }
        let mut found = false;
        for d in self.selected() {
            d.start();
            found = true;
        }
        found
    }
    /// One acknowledging target is enough to hold SDA low.
    pub fn write(&mut self, b: u8) -> bool {
        self.selected().fold(false, |ack, d| d.write(b) | ack)
    }
    pub fn read(&mut self) -> u8 {
        self.target().map_or(255, I2cComponent::read)
    }
    pub fn master_ack(&mut self, ack: bool) {
        if let Some(d) = self.target() {
            d.read_ack(ack)
        }
    }
    pub fn stop(&mut self) {
        self.selected().for_each(I2cComponent::stop);
        self.active = Selection::None;
    }
}

impl crate::state::RestoreState for I2cPort {
    fn validate_restored(&self) -> Result<(), crate::state::StateError> {
        let valid = self.components.iter().all(|d| {
            d.address() < 128
                && match d {
                    I2cComponent::Eeprom24 {
                        memory,
                        page_size,
                        address_bytes,
                        pointer,
                        remaining,
                        pending,
                        ..
                    } => {
                        valid_geometry(memory.len(), *page_size, *address_bytes)
                            && *pointer < memory.len()
                            && remaining <= address_bytes
                            && pending.as_ref().is_none_or(|(base, page)| {
                                *remaining == 0
                                    && page.len() == *page_size
                                    && *base < memory.len()
                                    && base.is_multiple_of(*page_size)
                            })
                    }
                    I2cComponent::Custom(_) | I2cComponent::RegisterFile { .. } => true,
                }
        });
        if valid
            && self.routes.len() == self.components.len()
            && self.has_routes == self.routes.iter().any(|l| l.route.is_some())
            && self.routes.iter().all(|l| l.route.is_some() || l.linked)
            && match self.active {
                Selection::One(i) => self.routes.get(i).is_some_and(|l| l.linked),
                _ => true,
            }
        {
            Ok(())
        } else {
            Err(crate::state::StateError::InvalidState(
                "I2C port state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}

pub trait I2cHost {
    fn attach_i2c(&mut self, target: Box<dyn I2cTarget>) -> Result<usize, String>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus_component::BusSignal;

    #[derive(Clone, Debug)]
    struct Listener {
        address: u8,
        general: bool,
        acks: bool,
        log: std::sync::Arc<std::sync::Mutex<Vec<(u8, u8)>>>,
    }
    impl crate::components::external::Component for Listener {
        fn id(&self) -> &str {
            "listener"
        }
        fn pins(&self) -> Vec<(BusSignal, String)> {
            vec![]
        }
    }
    impl I2cTarget for Listener {
        fn address(&self) -> u8 {
            self.address
        }
        fn accepts_general_call(&self) -> bool {
            self.general
        }
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn write(&mut self, byte: u8) -> bool {
            self.log.lock().unwrap().push((self.address, byte));
            self.acks
        }
        fn read(&mut self) -> u8 {
            0
        }
    }

    // UM10204 §3.1.13. Address 0 with the write bit reaches every device that wants it.
    #[test]
    fn a_general_call_reaches_all_listeners() {
        let log = std::sync::Arc::<std::sync::Mutex<Vec<_>>>::default();
        let mut p = I2cPort::default();
        p.attach(I2cComponent::register_file(0x10));
        for (address, general, acks) in
            [(0x20, true, true), (0x21, false, true), (0x22, true, false)]
        {
            p.attach(I2cComponent::Custom(Box::new(Listener {
                address,
                general,
                acks,
                log: log.clone(),
            })));
        }
        p.start();
        assert!(p.address(0, false));
        assert!(p.write(6));
        p.stop();
        assert!(!p.write(7));
        assert!(!p.address(0, true));
        assert_eq!(*log.lock().unwrap(), [(0x20, 6), (0x22, 6)]);

        let mut quiet = I2cPort::default();
        quiet.attach(I2cComponent::register_file(0x10));
        assert!(!quiet.address(0, false));
    }

    #[test]
    fn lost_link_aborts_page_even_if_restored_before_stop() {
        use crate::state::RestoreState;
        let mut p = I2cPort::default();
        p.attach_routed(
            I2cComponent::eeprom24(80, 256, 8, 1),
            I2cRoute { scl: 1, sda: 2 },
        );
        assert!(p.has_routes());
        assert!(!p.address(80, false));
        p.refresh_links(|_| true);
        p.start();
        assert!(p.address(80, false));
        assert!(p.write(7) && p.write(42));
        p.refresh_links(|_| false);
        assert!(!p.write(43));
        assert_eq!(p.read(), 255);
        p.refresh_links(|_| true);
        assert!(!p.write(44));
        p.stop();
        p.start();
        assert!(p.address(80, false));
        assert!(p.write(7));
        p.start();
        assert!(p.address(80, true));
        assert_eq!(p.read(), 255);
        p.stop();
        let i = p.attach(I2cComponent::register_file(80));
        p.refresh_links(|_| false);
        assert!(p.address(80, true));
        assert_eq!(p.read(), 0);
        p.validate_restored().unwrap();
        p.routes[i].linked = false;
        assert!(p.validate_restored().is_err());
    }

    #[test]
    fn routing_and_register_wrap() {
        let mut p = I2cPort::default();
        assert!(p.is_empty());
        p.attach(I2cComponent::register_file(3));
        p.start();
        assert!(!p.address(4, false));
        assert!(!p.write(8));
        assert_eq!(p.read(), 255);
        assert!(p.address(3, false));
        for b in [255, 1, 2] {
            assert!(p.write(b));
        }
        p.start();
        assert!(!p.write(4));
        p.address(3, false);
        p.write(255);
        p.start();
        p.address(3, true);
        assert_eq!(p.read(), 1);
        p.master_ack(true);
        assert_eq!(p.read(), 2);
        p.master_ack(false);
        p.stop();
        assert_eq!(p.read(), 255);
    }
    #[test]
    fn eeprom_programs_only_on_stop() {
        let mut d = I2cComponent::eeprom24(80, 256, 8, 1);
        d.start();
        d.write(7);
        d.write(42);
        let I2cComponent::Eeprom24 { memory, .. } = &d else {
            unreachable!()
        };
        assert_eq!(memory[7], 255);
        d.stop();
        d.start();
        d.write(7);
        d.start();
        assert_eq!(d.read(), 42);
    }

    #[test]
    fn eeprom_repeated_start_discards_page() {
        let mut d = I2cComponent::eeprom24(80, 256, 8, 1);
        d.start();
        for byte in [7, 42, 43] {
            d.write(byte);
        }
        d.start();
        d.stop();
        for addr in [7, 0] {
            d.start();
            d.write(addr);
            d.start();
            assert_eq!(d.read(), 255);
        }
    }

    #[test]
    fn page_wrap_and_random_read() {
        let mut d = I2cComponent::eeprom24(80, 512, 8, 2);
        d.start();
        for b in [1, 7, 42, 43] {
            assert!(d.write(b));
        }
        d.stop();
        for (a, v) in [(0, 43), (7, 42), (8, 255)] {
            d.start();
            d.write(1);
            d.write(a);
            d.start();
            assert_eq!(d.read(), v);
        }
    }
}
