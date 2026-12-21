mod common;
use essiun_core::debug::{DebugTarget, arm_reg};
use essiun_gdb::{EventLoop, GdbTarget};
use gdbstub::{
    conn::{Connection, ConnectionExt},
    stub::GdbStub,
};
use std::{collections::VecDeque, io};

#[derive(Default)]
struct MockConn {
    input: VecDeque<u8>,
    output: Vec<u8>,
}
impl MockConn {
    fn send_packet(&mut self, payload: &str) {
        let checksum = payload.bytes().fold(0u8, u8::wrapping_add);
        self.input
            .extend(format!("+${payload}#{checksum:02x}").bytes());
    }

    fn responses(&self) -> Vec<String> {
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

#[test]
fn h743_rsp() {
    let mut sys = common::program(&[0x2001, 0x2102, 0xe7fe]);
    assert!(sys.write_register(0, arm_reg::S0, 0x12345678));
    assert!(sys.write_register(0, arm_reg::S0 + 1, 0xabcdef01));
    let mut target = GdbTarget::new(sys);
    let mut conn = MockConn::default();
    for packet in [
        "qSupported:swbreak+",
        "qXfer:features:read:target.xml:0,fff",
        "qProcessInfo",
        "g",
        "p17",
        "P17=0100000002000000",
        "Z0,8000102,2",
        "Hc1",
        "c",
        "pf",
        "s",
        "pf",
        "D",
    ] {
        conn.send_packet(packet);
    }
    GdbStub::new(&mut conn as &mut dyn ConnectionExt<Error = io::Error>)
        .run_blocking::<EventLoop<_, _>>(&mut target)
        .unwrap();
    let r = conn.responses();
    assert!(r[1].contains("org.gnu.gdb.arm.vfp"));
    assert!(r[2].contains("61726d7637656d2d6e6f6e652d65616269"));
    assert_eq!(r[3].len(), 448);
    assert_eq!(&r[3][184..200], "7856341201efcdab");
    assert_eq!(r[4], "7856341201efcdab");
    assert_eq!(target.sys.read_register(0, arm_reg::S0), Some(1));
    assert_eq!(target.sys.read_register(0, arm_reg::S0 + 1), Some(2));
    assert!(r[8].contains("swbreak:;"), "{r:?}");
    assert_eq!(r[9], "02010008");
    assert_eq!(r[11], "04010008");
}

// GDB's pipe transport also works on builders without loopback networking.
#[cfg(unix)]
#[test]
fn real_gdb() {
    use std::{
        io::{self, Read, Write},
        process::Command,
    };
    struct Pipe;
    impl Connection for Pipe {
        type Error = io::Error;
        fn write(&mut self, b: u8) -> io::Result<()> {
            io::stdout().write_all(&[b])
        }
        fn flush(&mut self) -> io::Result<()> {
            io::stdout().flush()
        }
    }
    impl ConnectionExt for Pipe {
        fn read(&mut self) -> io::Result<u8> {
            let mut b = [0];
            io::stdin().read_exact(&mut b)?;
            Ok(b[0])
        }
        fn peek(&mut self) -> io::Result<Option<u8>> {
            Ok(None)
        }
    }
    if std::env::var_os("ESSIUN_H743_GDB_PIPE").is_some() {
        let mut target = GdbTarget::new(common::program(&[0x2001, 0x2102, 0xe7fe]));
        GdbStub::new(Pipe)
            .run_blocking::<EventLoop<_, _>>(&mut target)
            .unwrap();
        return;
    }
    let mut cmd = Command::new("arm-none-eabi-gdb");
    cmd.env("ESSIUN_H743_GDB_PIPE", "1")
        .args(["-nx", "--batch"]);
    let exe = std::env::current_exe().unwrap();
    for ex in [
        &format!(
            "target remote | '{}' --exact real_gdb --nocapture",
            exe.display()
        ),
        "break *0x08000102",
        "continue",
        "stepi",
        "info registers",
        "p $d0",
        "p $s1",
        "p $basepri",
        "detach",
    ] {
        cmd.args(["-ex", ex]);
    }
    let out = match cmd.output() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        r => r.unwrap(),
    };
    let log = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success()
            && log.contains("Breakpoint 1,")
            && log.contains("0x08000104")
            && log.contains("$3 = 0")
            && !log.contains("void"),
        "{log} {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
