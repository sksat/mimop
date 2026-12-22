//! Mainline name of the shared PMSA model.
use crate::pmsa::V7;
pub use crate::pmsa::{Access, default_map_xn};
pub type Pmsa<const N: usize> = crate::pmsa::Pmsa<N, V7>;
