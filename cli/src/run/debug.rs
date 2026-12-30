use mimop_bmp::{BmpServer, DapTarget, DebugExecution, serve};
use std::net::TcpListener;
pub(super) fn run_gdb_server<T: mimop_gdb::GdbDebuggee>(
    soc: &mut T,
    fresh: impl FnOnce() -> T,
    port: u16,
) -> Result<(), String> {
    use gdbstub::stub::{DisconnectReason, GdbStub};
    use mimop_gdb::{EventLoop, GdbTarget};

    let addr = format!("127.0.0.1:{}", port);
    let listener = TcpListener::bind(&addr).map_err(|e| format!("bind failed: {}", e))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!("Waiting for GDB connection on {bound}...");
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
    port: u16,
    keep_alive: bool,
) -> Result<T, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("BMP bind: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!("BMP: waiting for connection on {addr}...");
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
        eprintln!("BMP: connected from {peer}");
        stream.set_nonblocking(true).map_err(|e| e.to_string())?;
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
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
