use crate::can::CanFrame;
use crate::record::session::{CableFrame, FrameSource};
use crate::scenario::engine::{Event, EventKind};
use crate::scenario::report::RecentFrame;
use std::fmt::Write;
use std::rc::Rc;

/// All (byte offset, bytes) runs must match. An empty pattern matches any frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FramePattern(pub Vec<(usize, Vec<u8>)>);

impl FramePattern {
    pub fn matches(&self, data: &[u8]) -> bool {
        self.0.iter().all(|(offset, bytes)| {
            data.get(*offset..)
                .is_some_and(|tail| tail.starts_with(bytes))
        })
    }
    pub fn describe(&self) -> String {
        let mut text = String::from("ethernet frame");
        for (offset, bytes) in &self.0 {
            write!(text, " [{offset}]={}", hex(bytes)).unwrap();
        }
        text
    }
}

/// Fields that are absent match any frame.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanPattern {
    pub id: Option<u32>,
    pub extended: Option<bool>,
    pub remote: Option<bool>,
    /// A CAN FD frame.
    pub fd: Option<bool>,
    /// A CAN FD frame that switches the bit rate for its data.
    pub brs: Option<bool>,
    pub data: Option<Vec<u8>>,
}

impl CanPattern {
    pub fn matches(&self, f: &CanFrame) -> bool {
        self.id.is_none_or(|id| id == f.id)
            && self.extended.is_none_or(|v| v == f.extended)
            && self.remote.is_none_or(|v| v == f.remote)
            && self.fd.is_none_or(|v| v == f.fd)
            && self.brs.is_none_or(|v| v == f.brs)
            && self.data.as_ref().is_none_or(|data| *data == f.data)
    }
    pub fn describe(&self) -> String {
        let mut text = String::from("frame");
        if let Some(id) = self.id {
            write!(text, " 0x{id:x}").unwrap();
        }
        for (name, value) in [
            ("extended", self.extended),
            ("remote", self.remote),
            ("fd", self.fd),
            ("brs", self.brs),
        ] {
            if let Some(value) = value {
                write!(text, " {name}={value}").unwrap();
            }
        }
        if let Some(data) = &self.data {
            write!(text, " data={}", hex(data)).unwrap();
        }
        text
    }
}

pub(crate) fn frame_head(data: &[u8]) -> String {
    hex(&data[..data.len().min(64)])
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(text, "{b:02x}").unwrap();
    }
    text
}

#[derive(Default)]
pub(crate) struct FrameHistory(Vec<(u64, Rc<[u8]>)>);
impl FrameHistory {
    pub fn finish_boundary(
        &mut self,
        tick: u64,
        events: &mut Vec<Event>,
        lines: &mut Vec<Event>,
        frames: Vec<CableFrame>,
    ) {
        events.append(lines);
        for frame in frames {
            if frame.source == FrameSource::Firmware {
                let data: Rc<[u8]> = frame.data.into();
                if self.0.len() == 8 {
                    self.0.remove(0);
                }
                self.0.push((tick, data.clone()));
                events.push(Event {
                    tick,
                    kind: EventKind::Frame(data),
                });
            }
        }
    }
    pub fn recent(&self) -> Vec<RecentFrame> {
        self.0
            .iter()
            .map(|&(tick, ref data)| RecentFrame {
                tick,
                length: data.len(),
                head: frame_head(data),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_follows_completed_lines() {
        let mut events = vec![];
        let mut lines = vec![Event {
            tick: 7,
            kind: EventKind::UartLine(0, "ok".into()),
        }];
        let frames = [FrameSource::Host, FrameSource::Firmware].map(|source| CableFrame {
            ns: 50,
            source,
            data: vec![1; 14],
        });
        FrameHistory::default().finish_boundary(7, &mut events, &mut lines, frames.into());
        assert!(matches!(
            events.as_slice(),
            [
                Event {
                    kind: EventKind::UartLine(..),
                    ..
                },
                Event {
                    tick: 7,
                    kind: EventKind::Frame(_)
                }
            ]
        ));
    }
}
