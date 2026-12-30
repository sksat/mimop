use super::*;
use mimop_core::state::SaveState;
const SCHEMA_VERSION: u32 = <Pico2Wiring as Wiring>::SCHEMA_VERSION;
include!("state_tests.rs");
