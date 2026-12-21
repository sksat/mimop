use gdbstub::conn::{Connection, ConnectionExt};
use std::{collections::VecDeque, io};

#[derive(Default)]
pub struct MockConn {
    input: VecDeque<u8>,
    output: Vec<u8>,
}
impl MockConn {
    pub fn send_packet(&mut self, payload: &str) {
        let checksum = payload.bytes().fold(0u8, u8::wrapping_add);
        self.input
            .extend(format!("+${payload}#{checksum:02x}").bytes());
    }

    pub fn responses(&self) -> Vec<String> {
        std::str::from_utf8(&self.output)
            .unwrap()
            .split('$')
            .skip(1)
            .map(|frame| {
                let (payload, _) = frame.split_once('#').unwrap();
                // The g packet length is measured after RSP run-length expansion.
                let mut decoded = String::new();
                let mut chars = payload.chars();
                while let Some(c) = chars.next() {
                    if c == '*' {
                        let count = chars.next().unwrap() as usize - 29;
                        decoded.extend(std::iter::repeat_n(
                            decoded.chars().next_back().unwrap(),
                            count,
                        ));
                    } else {
                        decoded.push(c);
                    }
                }
                decoded
            })
            .collect()
    }
}
impl Connection for MockConn {
    type Error = io::Error;
    fn write(&mut self, b: u8) -> io::Result<()> {
        self.output.push(b);
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl ConnectionExt for MockConn {
    fn read(&mut self) -> io::Result<u8> {
        self.input
            .pop_front()
            .ok_or(io::ErrorKind::UnexpectedEof.into())
    }
    fn peek(&mut self) -> io::Result<Option<u8>> {
        Ok(self.input.front().copied())
    }
}
