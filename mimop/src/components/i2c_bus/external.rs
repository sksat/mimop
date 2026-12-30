use super::*;
use crate::board_io::{I2cResult, I2cTransfer};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct External {
    pub request: I2cTransfer,
    pub output: I2cResult,
    pub written: usize,
}

impl External {
    pub fn advance(&mut self, reading: &mut bool, event: Event, reply: Reply) -> Option<Event> {
        let x = &self.request;
        match event {
            Start | Restart => Some(Address(x.address, *reading)),
            Address(..) | Write(_) => {
                self.output.acks.push(reply == Reply::Ack);
                if reply == Reply::Nack {
                    return Some(Stop);
                }
                if *reading {
                    return Some(Read);
                }
                if let Some(&byte) = x.write.get(self.written) {
                    self.written += 1;
                    Some(Write(byte))
                } else if x.read > 0 && x.restart {
                    *reading = true;
                    Some(Restart)
                } else {
                    Some(Stop)
                }
            }
            Read => {
                if let Reply::Byte(byte) = reply {
                    self.output.bytes.push(byte)
                }
                Some(Ack(self.output.bytes.len() < x.read as usize))
            }
            Ack(ack) => Some(if ack { Read } else { Stop }),
            Stop if !*reading && x.read > 0 && self.output.acks.last() == Some(&true) => {
                *reading = true;
                Some(Start)
            }
            Stop => None,
        }
    }
}
