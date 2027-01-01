mod rv;
use super::{Board, is_elf};
use mimop_bmp::{BmpServer, DapTarget, DebugExecution, serve};
pub(super) use rv::RvProbe;
use std::net::TcpListener;
use std::path::Path;

pub(super) fn run_gdb_server<T: mimop_gdb::GdbDebuggee>(
    soc: &mut T,
    fresh: impl FnOnce() -> T,
    endpoint: Endpoint<'_>,
) -> Result<(), String> {
    use gdbstub::stub::{DisconnectReason, GdbStub};
    use mimop_gdb::{EventLoop, GdbTarget};

    let addr = format!("127.0.0.1:{}", endpoint.port);
    let listener = TcpListener::bind(&addr).map_err(|e| format!("bind failed: {}", e))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!("Waiting for GDB connection on {bound}...");
    if let Some(command) = endpoint.gdb(bound.port()) {
        eprintln!("Connect with:\n  {command}");
    }
    let (stream, peer) = listener
        .accept()
        .map_err(|e| format!("accept failed: {}", e))?;
    eprintln!("GDB connected from {}", peer);

    let mut target = GdbTarget::new(std::mem::replace(soc, fresh()));
    let session = GdbStub::new(stream).run_blocking::<EventLoop<T, _>>(&mut target);
    *soc = target.sys;
    match session {
        Ok(reason) => {
            match reason {
                DisconnectReason::Disconnect => eprintln!("GDB client disconnected."),
                DisconnectReason::TargetExited(code) => {
                    eprintln!("Target exited with code {}", code)
                }
                DisconnectReason::TargetTerminated(sig) => {
                    eprintln!("Target terminated with signal {:?}", sig)
                }
                DisconnectReason::Kill => eprintln!("GDB kill command received."),
            }
            Ok(())
        }
        Err(e) => Err(format!("GDB server error: {e:?}")),
    }
}

pub(super) fn listen_bmp<T: DapTarget + DebugExecution>(
    mut sys: T,
    endpoint: Endpoint<'_>,
    keep_alive: bool,
) -> Result<T, String> {
    let listener =
        TcpListener::bind(("127.0.0.1", endpoint.port)).map_err(|e| format!("BMP bind: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let name = if endpoint.glasgow { "Glasgow" } else { "BMP" };
    eprintln!("{name}: waiting for connection on {addr}...");
    if let Some(command) = endpoint.bmp(addr.port()) {
        eprintln!("Connect with:\n  {command}");
    }
    listener
        .set_nonblocking(keep_alive)
        .map_err(|e| e.to_string())?;
    loop {
        let (stream, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if !sys.poll() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("BMP accept: {e}")),
        };
        eprintln!("{name}: connected from {peer}");
        stream.set_nonblocking(true).map_err(|e| e.to_string())?;
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        if endpoint.glasgow {
            stream.set_nodelay(true).map_err(|e| e.to_string())?;
            let mut server = BmpServer::new(sys, reader, stream);
            server.run_glasgow()?;
            return Ok(server.into_target());
        }
        if !keep_alive {
            return serve(sys, reader, stream);
        }
        // Transport faults belong to one probe session. Halt and FPB state belong to the target.
        let mut server = BmpServer::new(sys, reader, stream);
        if let Err(e) = server.run() {
            eprintln!("BMP: {e}")
        }
        sys = server.into_target();
    }
}

pub struct Endpoint<'a> {
    port: u16,
    board: Board,
    pub(super) glasgow: bool,
    riscv: bool,
    elf: Option<&'a str>,
}

impl<'a> Endpoint<'a> {
    pub(super) fn new(port: u16, board: Board, path: Option<&'a Path>, data: &[u8]) -> Self {
        Self {
            glasgow: false,
            riscv: data.get(18..20) == Some(&[243, 0]),
            port,
            board,
            elf: path.filter(|_| is_elf(data)).and_then(Path::to_str),
        }
    }
    pub(super) fn glasgow(mut self, enabled: bool) -> Self {
        self.glasgow = enabled;
        self
    }
    fn gdb(&self, port: u16) -> Option<String> {
        let path = shell_path(self.elf?);
        let tool = if matches!(self.board, Board::ArduinoNano | Board::ArduinoUno) {
            "avr-gdb"
        } else {
            "gdb-multiarch"
        };
        Some(format!("{tool} {path} -ex 'target remote :{port}'"))
    }
    fn bmp(&self, port: u16) -> Option<String> {
        let path = shell_path(self.elf?);
        let selector = if self.glasgow {
            "20b7:9db1:tcp"
        } else {
            "1d50:6018"
        };
        if matches!(self.board, Board::XiaoCh32x035) && !self.glasgow {
            return Some(format!(
                "probe-rs read --probe {selector}:127.0.0.1:{port} --protocol jtag --chip CH32X035G8U6 b32 0 1"
            ));
        }
        let command = format!("probe-rs run --probe {selector}:127.0.0.1:{port} --protocol swd");
        let chip = match self.board {
            Board::Nrf52840Dk | Board::Nrf52840Dongle | Board::XiaoNrf52840 => "nRF52840_xxAA",
            Board::NucleoF411re => "STM32F411RETx",
            Board::NucleoF446re => "STM32F446RETx",
            Board::BluePill => "STM32F103C8Tx",
            Board::NucleoG071rb => "STM32G071RBTx",
            Board::NucleoL476rg => "STM32L476RGTx",
            Board::NucleoH743zi2 => "STM32H743ZITx",
            Board::NucleoH753zi => "STM32H753ZITx",
            Board::Pico2 | Board::XiaoRp2350 if self.glasgow && self.riscv => "RP235x_riscv",
            Board::Pico2 | Board::XiaoRp2350 if self.glasgow => "RP235x",
            Board::Pico | Board::XiaoRp2040 if self.glasgow => "RP2040",
            _ => return None,
        };
        Some(format!("{command} --chip {chip} {path}"))
    }
}

fn shell_path(path: &str) -> String {
    let prefix = if path.starts_with('-') { "./" } else { "" };
    if path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"./_-".contains(&b))
    {
        format!("{prefix}{path}")
    } else {
        format!("'{prefix}{}'", path.replace('\'', r"'\''"))
    }
}

pub(super) fn machine_session<
    M: mimop::debug::DebugMachine + Default,
    P: mimop_gdb::SessionProfile,
>(
    soc: &mut M,
    endpoint: Endpoint<'_>,
) -> Result<(), String> {
    let mut t = mimop_gdb::Session::<M, P>::new(std::mem::take(soc));
    let result = run_gdb_server(&mut t, || mimop_gdb::Session::new(M::default()), endpoint);
    *soc = t.machine;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    fn endpoint(board: Board) -> Endpoint<'static> {
        Endpoint::new(0, board, Some(Path::new("fw.elf")), b"\x7fELF")
    }
    #[test]
    fn bound_port_and_shell_arguments() {
        let ep = endpoint(Board::Pico);
        assert_eq!(
            ep.gdb(1234).unwrap(),
            "gdb-multiarch fw.elf -ex 'target remote :1234'"
        );
        let quoted = Endpoint::new(
            0,
            Board::BluePill,
            Some(Path::new("a b'$(cmd).elf")),
            b"\x7fELF",
        );
        assert_eq!(
            quoted.gdb(1234).unwrap(),
            r"gdb-multiarch 'a b'\''$(cmd).elf' -ex 'target remote :1234'"
        );
        assert!(quoted.bmp(2345).unwrap().ends_with(r" 'a b'\''$(cmd).elf'"));
    }
    #[test]
    fn bmp_boards() {
        for (board, chip) in [
            (Board::NucleoF411re, "STM32F411RETx"),
            (Board::NucleoF446re, "STM32F446RETx"),
            (Board::BluePill, "STM32F103C8Tx"),
            (Board::NucleoG071rb, "STM32G071RBTx"),
            (Board::NucleoL476rg, "STM32L476RGTx"),
            (Board::NucleoH743zi2, "STM32H743ZITx"),
            (Board::NucleoH753zi, "STM32H753ZITx"),
        ] {
            assert_eq!(
                endpoint(board).bmp(2345).unwrap(),
                format!(
                    "probe-rs run --probe 1d50:6018:127.0.0.1:2345 --protocol swd --chip {chip} fw.elf"
                )
            );
        }
        for (board, chip) in [
            (Board::Pico, "RP2040"),
            (Board::XiaoRp2040, "RP2040"),
            (Board::Pico2, "RP235x"),
            (Board::XiaoRp2350, "RP235x"),
        ] {
            assert!(endpoint(board).bmp(2345).is_none());
            assert_eq!(
                endpoint(board).glasgow(true).bmp(2345).unwrap(),
                format!(
                    "probe-rs run --probe 20b7:9db1:tcp:127.0.0.1:2345 --protocol swd --chip {chip} fw.elf"
                )
            );
        }
    }
    #[test]
    fn no_commands_for_non_elf() {
        for data in [b"UF2\n", b"raw!"] {
            let ep = Endpoint::new(0, Board::Pico, Some(Path::new("fw.elf")), data);
            assert!(ep.bmp(1).is_none() && ep.gdb(1).is_none());
        }
    }
}
