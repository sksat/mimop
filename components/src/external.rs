//! Host-defined SPI and I2C components and their saved state.
use crate::{i2c_target::I2cTarget, spi_target::SpiTarget};
use mimop_core::{
    bus_component::BusSignal,
    state::{SaveState, StateError},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// Maximum opaque state per component, equal to the built-in W25Q16 capacity.
pub const MAX_COMPONENT_BYTES: usize = 2 * 1024 * 1024;

/// Identity and wiring must be stable across transfers and supplied by the factory.
/// Implement Clone for independent board snapshots. The default state methods
/// opt out of saving. A target that supports saving must implement both.
pub trait Component: std::fmt::Debug + Send + Sync {
    /// Unique instance identifier in a host registry.
    fn id(&self) -> &str;
    fn version(&self) -> u32 {
        1
    }
    /// SPI uses SCK, MOSI and/or MISO, and optionally active-low CS.
    /// I2C uses SCL and SDA. Use the board's pin names.
    fn pins(&self) -> Vec<(BusSignal, String)>;
    /// Include protocol progress, including the current CS level if needed.
    fn save(&self) -> Option<Vec<u8>> {
        None
    }
    /// Check all invariants before accepting bytes of this version.
    fn restore(&mut self, _bytes: &[u8]) -> Result<(), String> {
        Err("restore unsupported".into())
    }
}

#[derive(Clone)]
enum Factory {
    Spi(Rc<dyn Fn() -> Box<dyn SpiTarget>>),
    I2c(Rc<dyn Fn() -> Box<dyn I2cTarget>>),
}

/// Factories are local to this host. Each must return a fresh, independent target.
#[derive(Clone, Default)]
pub struct Registry(BTreeMap<String, Factory>);

// Serde's Deserialize has no context argument. Install factories only for
// the duration of synchronous decoding, including recursive host calls.
thread_local! {
    static ACTIVE: RefCell<Registry> = const {RefCell::new(Registry(BTreeMap::new()))};
}
struct Scope(Registry);
impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.replace(std::mem::take(&mut self.0));
    }
}
impl Registry {
    fn insert(&mut self, id: &str, f: Factory) -> Result<(), StateError> {
        use std::collections::btree_map::Entry;
        match self.0.entry(id.into()) {
            Entry::Vacant(e) => {
                e.insert(f);
                Ok(())
            }
            Entry::Occupied(_) => Err(StateError::DuplicateComponent(id.into())),
        }
    }
    pub fn register_spi(
        &mut self,
        id: &str,
        f: impl Fn() -> Box<dyn SpiTarget> + 'static,
    ) -> Result<(), StateError> {
        self.insert(id, Factory::Spi(Rc::new(f)))
    }
    pub fn register_i2c(
        &mut self,
        id: &str,
        f: impl Fn() -> Box<dyn I2cTarget> + 'static,
    ) -> Result<(), StateError> {
        self.insert(id, Factory::I2c(Rc::new(f)))
    }
    /// Decode into the board's temporary state. SaveState commits only after
    /// the complete board, including the new targets and routes, validates.
    pub fn restore(
        &self,
        board: &mut (impl SaveState + ?Sized),
        bytes: &[u8],
    ) -> Result<(), StateError> {
        let _scope = Scope(ACTIVE.replace(self.clone()));
        board.restore_state(bytes)
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot<'a> {
    #[serde(borrow)]
    id: &'a str,
    version: u32,
    address: Option<u8>,
    #[serde(borrow)]
    bytes: &'a [u8],
}

// RP ports store the pad route but have no separate address table.
trait Settings: Component {
    fn saved_address(&self) -> Option<u8>;
}
impl Settings for dyn SpiTarget {
    fn saved_address(&self) -> Option<u8> {
        None
    }
}
impl Settings for dyn I2cTarget {
    fn saved_address(&self) -> Option<u8> {
        Some(self.address())
    }
}

fn save<S: Serializer>(c: &(impl Settings + ?Sized), s: S) -> Result<S::Ok, S::Error> {
    let id = c.id();
    mimop_core::state::claim_component(id)
        .map_err(|e| serde::ser::Error::custom(e.during_codec()))?;
    let Some(bytes) = c.save() else {
        return Err(serde::ser::Error::custom(
            StateError::Unsupported(id.into()).during_codec(),
        ));
    };
    if bytes.len() > MAX_COMPONENT_BYTES {
        return Err(serde::ser::Error::custom(
            StateError::ComponentTooLarge(id.into()).during_codec(),
        ));
    }
    Snapshot {
        id,
        version: c.version(),
        address: c.saved_address(),
        bytes: &bytes,
    }
    .serialize(s)
}

impl Snapshot<'_> {
    fn load<T: ?Sized + Settings>(
        &self,
        make: impl FnOnce(Factory) -> Option<Box<T>>,
    ) -> Result<Box<T>, StateError> {
        let id = self.id;
        mimop_core::state::claim_component(id)?;
        if self.bytes.len() > MAX_COMPONENT_BYTES {
            return Err(StateError::ComponentTooLarge(id.into()));
        }
        let factory = ACTIVE.with_borrow(|r| r.0.get(id).cloned());
        let mut target = factory
            .and_then(make)
            .ok_or_else(|| StateError::UnknownComponent(id.into()))?;
        if target.id() != id || target.saved_address() != self.address {
            return Err(StateError::ComponentData(
                id.into(),
                "factory id or address mismatch".into(),
            ));
        }
        if target.version() != self.version {
            return Err(StateError::ComponentVersion(id.into(), self.version));
        }
        target
            .restore(self.bytes)
            .map_err(|e| StateError::ComponentData(id.into(), e))?;
        if target.id() != id
            || target.version() != self.version
            || target.saved_address() != self.address
        {
            return Err(StateError::ComponentData(
                id.into(),
                "identity changed".into(),
            ));
        }
        Ok(target)
    }
}

macro_rules! target {
    ($trait:ident,$kind:ident,$clone:ident) => {
        #[doc(hidden)]
        pub trait $clone {
            fn clone_target(&self) -> Box<dyn $trait>;
        }
        impl<T: $trait + Clone + 'static> $clone for T {
            fn clone_target(&self) -> Box<dyn $trait> {
                Box::new(self.clone())
            }
        }
        impl Clone for Box<dyn $trait> {
            fn clone(&self) -> Self {
                self.clone_target()
            }
        }
        impl Serialize for dyn $trait {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                save(self, s)
            }
        }
        impl<'de> Deserialize<'de> for Box<dyn $trait> {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                Snapshot::deserialize(d)?
                    .load(|factory| match factory {
                        Factory::$kind(f) => Some(f()),
                        _ => None,
                    })
                    .map_err(|e| serde::de::Error::custom(e.during_codec()))
            }
        }
    };
}
target!(SpiTarget, Spi, CloneSpi);
target!(I2cTarget, I2c, CloneI2c);
