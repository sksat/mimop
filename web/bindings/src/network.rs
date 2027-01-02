//! Boards of one project that run together.
use crate::{EmulatorBridge, bridge::Emulator, ethernet_records, input_js_error};
use mimop::{
    network::{Delay, Links, NetworkError},
    record::input::Level,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use wasm_bindgen::prelude::*;

/// The wires and cables between boards, and their common time. Each board keeps its
/// [`EmulatorBridge`]. Loading firmware into one of them needs a new network.
#[wasm_bindgen]
#[derive(Default)]
pub struct NetworkBridge {
    boards: Vec<Rc<RefCell<Emulator>>>,
    links: Links,
}

impl NetworkBridge {
    fn with<R>(&mut self, run: impl FnOnce(&mut Links, &mut [&mut Emulator]) -> R) -> R {
        let mut boards: Vec<_> = self.boards.iter().map(|board| board.borrow_mut()).collect();
        let mut nodes: Vec<&mut Emulator> = boards.iter_mut().map(|board| &mut **board).collect();
        run(&mut self.links, &mut nodes)
    }
    fn change(
        &mut self,
        change: impl FnOnce(&mut Links, &mut [&mut Emulator]) -> Result<(), NetworkError>,
    ) -> Result<(), JsValue> {
        self.with(change)
            .map_err(|e| input_js_error(&e.to_string()))
    }
}

#[wasm_bindgen]
impl NetworkBridge {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a board that has its firmware. Calls below name it by its place in this order.
    pub fn add(&mut self, id: &str, board: &EmulatorBridge) -> Result<(), JsValue> {
        let system = board.system.clone();
        self.links
            .add(id, mimop::network::Node::board(&*system.borrow()))
            .map_err(|e| input_js_error(&e.to_string()))?;
        self.boards.push(system);
        Ok(())
    }

    /// Connect pins. `pins` has the name of a board and of its pin for each end.
    pub fn connect(&mut self, pins: Vec<String>) -> Result<(), JsValue> {
        let pins: Vec<_> = pins
            .as_chunks()
            .0
            .iter()
            .map(|[board, pin]| (board.as_str(), pin.as_str()))
            .collect();
        self.change(|links, nodes| links.connect(nodes, &pins))
    }

    pub fn connect_ethernet(
        &mut self,
        boards: Vec<String>,
        latency_ns: f64,
        jitter_ns: f64,
        seed: u64,
    ) -> Result<(), JsValue> {
        let ids: Vec<_> = boards.iter().map(String::as_str).collect();
        let delay = Delay {
            latency: Duration::from_nanos(latency_ns as u64),
            jitter: Duration::from_nanos(jitter_ns as u64),
            seed,
        };
        self.change(|links, nodes| {
            links.connect_ethernet(nodes, &ids, delay)?;
            for id in ids {
                let index = links.index(id)?;
                // The links take the frames from the board.
                nodes[index].tap = None;
                links.observe_frames(index);
            }
            Ok(())
        })
    }

    /// Run all boards for a time in nanoseconds. Fails when a board halts.
    pub fn run(&mut self, ns: f64) -> Result<(), JsValue> {
        self.change(|links, nodes| links.run_for(nodes, Duration::from_nanos(ns as u64)))
    }

    /// Run one instruction on each board that is furthest behind.
    pub fn step(&mut self) -> Result<(), JsValue> {
        self.change(|links, nodes| links.step(nodes))
    }

    /// The time in nanoseconds that every board has reached.
    pub fn time(&self) -> f64 {
        self.links.time().as_nanos() as f64
    }

    /// Drive a wired pin and with it the whole wire: 1 high, 0 low, -1 release. Returns false if
    /// the pin has no wire.
    pub fn drive_gpio(&mut self, board: usize, pin: u8, level: i32) -> Result<bool, JsValue> {
        let level = match level {
            0 => Level::Low,
            1 => Level::High,
            _ => Level::Release,
        };
        self.with(|links, nodes| links.drive(nodes, board, pin, level))
            .map_err(|e| input_js_error(&e.to_string()))
    }

    /// The frames on the cable of a board, as [`EmulatorBridge::drain_ethernet_frames`] has them.
    pub fn drain_ethernet_frames(&mut self, board: usize) -> Vec<u8> {
        ethernet_records(self.links.take_frames(board))
    }

    /// What outputs disagreed since the last call, one text for each wire.
    pub fn take_conflicts(&mut self) -> Vec<String> {
        let conflicts = self.links.take_conflicts().into_iter();
        conflicts
            .map(|c| format!("{} at {:?}", c.pins.join(" and "), c.at))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pico() -> Option<EmulatorBridge> {
        let elf = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "rtt_counter")?;
        let mut bridge = EmulatorBridge::new("pico").unwrap();
        bridge.load_elf(&elf).unwrap();
        Some(bridge)
    }

    #[test]
    fn boards_share_wires_and_time() {
        let (Some(mut a), Some(b)) = (pico(), pico()) else {
            return;
        };
        let mut network = NetworkBridge::new();
        network.add("a", &a).unwrap();
        network.add("b", &b).unwrap();
        let pins = ["a", "GP2", "b", "GP3"].map(String::from);
        network.connect(pins.to_vec()).unwrap();
        assert!(network.drive_gpio(0, 2, 1).unwrap());
        assert!(!network.drive_gpio(0, 4, 1).unwrap());
        network.run(1e6).unwrap();
        assert_eq!(network.time(), 1e6);
        assert_eq!(a.current_tick(), b.current_tick());
        let high = |bridge: &EmulatorBridge, pin: u8| {
            let system = bridge.system.borrow();
            mimop::network::Node::board(&*system)
                .gpio_pad_levels()
                .is_some_and(|levels| levels >> pin & 1 == 1)
        };
        assert!(high(&a, 2) && high(&b, 3) && !high(&b, 2));
        // A reset of one board does not turn its time back.
        let before = a.current_tick();
        a.board_reset().unwrap();
        assert_eq!(a.current_tick(), before);
        network.run(1e6).unwrap();
        assert_eq!(a.current_tick(), b.current_tick());
        assert!(high(&a, 2) && high(&b, 3));
    }
}
