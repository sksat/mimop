pub mod native;
mod server;
#[cfg(test)]
mod tests;
mod wire;
use crate::{
    pace::Speed,
    run::{CliBoard, RunArgs},
};
use mimop::record::{
    input::{Action, Level, PinRef, UsbInput},
    session::{HOST_SOURCE, Session},
};
use serde_json::{Value, json};
#[cfg(test)]
use server::allowed;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use wire::*;
pub use wire::{TAIL, USB};

struct Peer {
    tx: mpsc::Sender<Packet>,
    cursor: Cursor,
    ended: bool,
}
enum Request {
    Join(u64, oneshot::Sender<mpsc::Receiver<Packet>>),
    Command(u64, Value, oneshot::Sender<Packet>),
    Chunk(u64, axum::body::Bytes),
}
#[derive(Default)]
struct Hub {
    peers: BTreeMap<u64, Peer>,
    owner: Option<u64>,
    lost_owner: Option<Instant>,
    /// Whether any client has seen this run.
    joined: bool,
    /// Streams whose beginning is no longer kept, one bit each.
    lost: u32,
    held: BTreeMap<String, Action>,
    paused: bool,
    step: bool,
    speed: Option<Speed>,
}
impl Hub {
    fn join(&mut self, id: u64) -> mpsc::Receiver<Packet> {
        self.joined = true;
        let (tx, rx) = mpsc::channel(1);
        self.peers.insert(
            id,
            Peer {
                tx,
                cursor: Cursor::new(self.lost),
                ended: false,
            },
        );
        self.owner.get_or_insert(id);
        rx
    }
    fn release(&mut self, s: &mut Session, b: &mut dyn CliBoard) -> Result<(), String> {
        for (_, action) in std::mem::take(&mut self.held) {
            s.push_host_input(b, action)?;
        }
        self.owner = None;
        self.lost_owner = None;
        Ok(())
    }
    fn expire(
        &mut self,
        now: Instant,
        s: &mut Session,
        b: &mut dyn CliBoard,
    ) -> Result<(), String> {
        self.peers.retain(|_, p| !p.tx.is_closed());
        if let Some(id) = self.owner
            && !self.peers.contains_key(&id)
            && now.duration_since(*self.lost_owner.get_or_insert(now)) >= Duration::from_millis(750)
        {
            self.release(s, b)?;
        }
        if self.owner.is_none() && self.peers.is_empty() {
            self.paused = false;
        }
        Ok(())
    }
}

pub struct Web {
    hub: Hub,
    rx: mpsc::Receiver<Request>,
    meta: Value,
    target: Speed,
    last: Instant,
    tick: u64,
    shutdown: Option<oneshot::Sender<()>>,
}
impl Web {
    /// Keep the history of an RTT channel at a bounded size.
    pub fn bound(&mut self, channel: usize, stream: &mut Vec<u8>) {
        if stream.len() > TAIL * 2 {
            let dropped = stream.len() - TAIL;
            stream.drain(..dropped);
            self.pruned(RTT + channel, dropped);
        }
    }
    pub fn pruned(&mut self, stream: usize, dropped: usize) {
        self.hub.lost |= 1 << stream;
        for peer in self.hub.peers.values_mut() {
            peer.cursor.pruned(stream, dropped);
        }
    }
    pub fn start(
        args: &RunArgs,
        name: &str,
        b: &dyn CliBoard,
        target: Speed,
    ) -> Result<Option<Self>, String> {
        let Some(addr) = args.web else {
            return Ok(None);
        };
        let (tx, rx) = mpsc::channel(64);
        let (shutdown, stop) = oneshot::channel();
        let id = server::start(addr, args.web_root.as_deref(), tx, stop)?;
        let firmware = args
            .firmware
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|p| p.to_str());
        let meta = metadata(b, &id, name, firmware, args);
        Ok(Some(Self {
            hub: Hub::default(),
            rx,
            meta,
            target,
            last: Instant::now(),
            tick: b.current_tick().0,
            shutdown: Some(shutdown),
        }))
    }
    fn publish(&mut self, b: &mut dyn CliBoard, streams: &[&[u8]], end: Option<&str>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        let speed = b.current_tick().0.saturating_sub(self.tick) as f64
            / b.sys_clk_hz() as f64
            / dt.max(1e-6);
        self.last = now;
        self.tick = b.current_tick().0;
        if self.hub.peers.is_empty() {
            return;
        }
        let mut state = state(b, &self.meta, self.hub.paused, self.target, speed, end);
        if let Some(h) = b.usb() {
            state["usb"] = serde_json::from_str(&crate::web_json::usb_state_json(h)).unwrap();
            if let Some(peer) = b.usb_peer_state() {
                state["usb"]["peer"] = json!(peer);
            }
        }
        for (&id, p) in &mut self.hub.peers {
            if !p.ended
                && let Ok(slot) = p.tx.try_reserve()
            {
                // Only advance the terminal cursor once this whole cut fits.
                slot.send(packet(
                    &mut p.cursor,
                    state.clone(),
                    b,
                    streams,
                    self.hub.owner == Some(id),
                ));
                p.ended = end.is_some();
            }
        }
    }
    pub fn service(
        &mut self,
        s: &mut Session,
        b: &mut dyn CliBoard,
        rtt: &[Vec<u8>; 2],
    ) -> Result<(bool, Option<Speed>), String> {
        let mut restart = false;
        loop {
            self.hub.expire(Instant::now(), s, b)?;
            let mut dirty = false;
            for _ in 0..64 {
                let Ok(req) = self.rx.try_recv() else { break };
                dirty = true;
                match req {
                    Request::Join(id, reply) => {
                        let _ = reply.send(self.hub.join(id));
                    }
                    Request::Chunk(id, _) => {
                        self.hub.peers.remove(&id);
                    }
                    Request::Command(id, v, reply) => {
                        let _ = reply.send(vec![ack(&v, self.hub.command(id, &v, s, b))]);
                    }
                }
                if self.hub.step {
                    break;
                }
            }
            if let Some(target) = self.hub.speed.take() {
                self.target = target;
                restart = true
            }
            if dirty || self.last.elapsed() >= Duration::from_millis(33) {
                let streams: [&[u8]; STREAMS] = std::array::from_fn(|i| {
                    if i == USB {
                        s.usb_tx()
                    } else if i == IMAGE {
                        &[]
                    } else if i < RTT {
                        s.uart_tx(i as u8)
                    } else {
                        &rtt[i - RTT]
                    }
                });
                self.publish(b, &streams, None);
            }
            if !self.hub.paused || self.hub.step || s.interrupted() {
                return Ok((
                    std::mem::take(&mut self.hub.step),
                    restart.then_some(self.target),
                ));
            }
            restart = true;
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn answer_after_end(&mut self) {
        for _ in 0..64 {
            let Ok(req) = self.rx.try_recv() else { break };
            match req {
                Request::Join(id, reply) => {
                    let _ = reply.send(self.hub.join(id));
                }
                Request::Chunk(_, bytes) => drop(bytes),
                Request::Command(_, v, reply) => {
                    let _ = reply.send(vec![ack(&v, Err("run ended".into()))]);
                }
            }
        }
    }
    pub fn finish(
        &mut self,
        b: &mut dyn CliBoard,
        usb: &[u8],
        uart: &[Vec<u8>; 8],
        rtt: &[Vec<u8>; 2],
        reason: &str,
        interrupt: &std::sync::atomic::AtomicBool,
    ) {
        // A short run can end before the first service boundary.
        self.answer_after_end();
        self.hub.peers.retain(|_, p| !p.tx.is_closed());
        if self.hub.joined && self.hub.peers.is_empty() {
            return;
        }
        eprintln!(
            "Run ended ({reason}). {} or Ctrl+C.",
            if self.hub.joined {
                "Waiting for browser clients to leave"
            } else {
                "Waiting for a browser client"
            }
        );
        let streams: [&[u8]; STREAMS] = std::array::from_fn(|i| {
            if i == USB {
                usb
            } else if i == IMAGE {
                &[]
            } else if i < RTT {
                uart[i].as_slice()
            } else {
                rtt[i - RTT].as_slice()
            }
        });
        while !interrupt.load(std::sync::atomic::Ordering::Relaxed) {
            self.hub.peers.retain(|_, p| !p.tx.is_closed());
            if self.hub.joined && self.hub.peers.is_empty() {
                break;
            }
            self.answer_after_end();
            if self.hub.peers.values().any(|p| !p.ended) {
                self.publish(b, &streams, Some(reason))
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Web {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}
