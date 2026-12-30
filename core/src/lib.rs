//! Architecture-agnostic emulation core (virtual-time scheduler, bus fabric, board observation API) for the mimop microcontroller emulator.

pub mod arm;
pub mod assert_dsl;
pub mod board;
pub mod board_io;
pub mod bus;
pub mod bus_component;
pub mod debug;
pub mod defmt_bridge;
pub mod ethernet;
pub mod event;
pub mod exec_observe;
pub mod fault;
pub mod hex;
pub mod isa_spec;
pub mod lenient_mmio;
pub mod op_limits;
pub mod profile;
pub mod rtt;
pub mod rtt_poller;
pub mod scheduler;
pub mod state;
pub mod time;
pub mod trace;

pub mod semihosting;
pub mod usb;
