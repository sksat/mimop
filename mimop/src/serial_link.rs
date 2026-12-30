use crate::run::CliBoard;
use mimop_record::{
    input::{Action, UsbInput},
    session::{HOST_SOURCE, Session},
};
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    time::{Duration, Instant},
};

#[cfg(unix)]
mod pty;

#[derive(Clone, Debug)]
pub struct Spec {
    pub port: u8,
    kind: Kind,
    nowait: bool,
}

#[derive(Clone, Debug)]
enum Kind {
    File(PathBuf),
    Tcp(u16),
    Pty(Option<PathBuf>),
}

pub const USB: u8 = mimop_record::session::UART_PORTS as u8;
fn label(port: u8) -> String {
    if port == USB {
        "usb".into()
    } else {
        format!("uart{port}")
    }
}
impl Spec {
    pub fn usb(value: &str) -> Result<Self, &'static str> {
        Self::endpoint(USB, value)
    }

    pub fn interactive(&self) -> bool {
        !matches!(self.kind, Kind::File(_))
    }
}

impl std::str::FromStr for Spec {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (port, value) = s.split_once('=').ok_or("use PORT=ENDPOINT")?;
        let port = port.strip_prefix("uart").unwrap_or(port);
        let port = port
            .parse::<u8>()
            .ok()
            .filter(|p| *p < 8 && port.len() == 1)
            .ok_or("use UART port 0..7")?;
        Self::endpoint(port, value)
    }
}
impl Spec {
    fn endpoint(port: u8, value: &str) -> Result<Self, &'static str> {
        if let Some(path) = value.strip_prefix("file:") {
            if path.is_empty() {
                return Err("use file:PATH");
            }
            return Ok(Self {
                port,
                kind: Kind::File(path.into()),
                nowait: false,
            });
        }
        let stripped = value.strip_suffix(",nowait");
        let value = stripped.unwrap_or(value);
        let kind = if let Some(num) = value.strip_prefix("tcp:") {
            Kind::Tcp(num.parse().map_err(|_| "use tcp:PORT (loopback only)")?)
        } else if value == "pty" {
            Kind::Pty(None)
        } else if let Some(link) = value.strip_prefix("pty:").filter(|l| !l.is_empty()) {
            Kind::Pty(Some(link.into()))
        } else {
            return Err("use pty[:LINK], tcp:PORT or file:PATH");
        };
        Ok(Self {
            port,
            kind,
            nowait: stripped.is_some(),
        })
    }
}

enum Socket {
    Tcp(TcpListener, Option<TcpStream>),
    #[cfg(unix)]
    Pty(pty::Pty),
}

#[derive(Default)]
pub struct Link {
    port: u8,
    dtr: Option<bool>,
    usb_cursor: usize,
    files: Vec<(PathBuf, File)>,
    total: usize,
    /// How much of the total the session no longer has.
    pruned: usize,
    /// Leave the TX in the session, for check or a browser.
    keep: bool,
    socket: Option<Socket>,
    wait: bool,
    connected: bool,
    draining: bool,
    pending: VecDeque<u8>,
    dropped: u64,
}

fn retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

impl Link {
    pub fn open<'a>(
        specs: impl Iterator<Item = &'a Spec>,
        keep: bool,
        session: &Session<'_>,
    ) -> Result<Vec<Self>, String> {
        let mut links = Vec::<Self>::new();
        for spec in specs {
            let port = spec.port;
            let name = label(port);
            if !links.iter().any(|l| l.port == port) {
                links.push(Self {
                    port,
                    keep: port != USB,
                    ..Self::default()
                });
            }
            let l = links.iter_mut().find(|l| l.port == port).unwrap();
            l.wait |= spec.interactive() && !spec.nowait;
            l.keep &= keep || !spec.interactive();
            match &spec.kind {
                Kind::File(path) => l.files.push((
                    path.clone(),
                    File::create(path).map_err(|e| format!("{}: {e}", path.display()))?,
                )),
                Kind::Tcp(n) => {
                    let listener = TcpListener::bind(("127.0.0.1", *n))
                        .and_then(|s| {
                            s.set_nonblocking(true)?;
                            Ok(s)
                        })
                        .map_err(|e| format!("{name}: tcp:{n}: {e}"))?;
                    eprintln!(
                        "{name}: tcp {}",
                        listener.local_addr().map_err(|e| e.to_string())?
                    );
                    l.socket = Some(Socket::Tcp(listener, None));
                }
                #[cfg(unix)]
                Kind::Pty(link) => {
                    l.socket = Some(Socket::Pty(
                        pty::Pty::open(port, link.as_deref())
                            .map_err(|e| format!("{name}: {e}"))?,
                    ))
                }
                #[cfg(not(unix))]
                Kind::Pty(link) => {
                    let path = link
                        .as_deref()
                        .unwrap_or_else(|| std::path::Path::new("pty"));
                    return Err(format!("{}: PTY unavailable; use tcp:PORT", path.display()));
                }
            }
        }
        for l in &links {
            if l.wait {
                eprintln!(
                    "{}: waiting for a peer (add ,nowait to start without one)",
                    label(l.port)
                );
            }
        }
        let mut ready = Instant::now();
        while !session.interrupted() {
            for l in &mut links {
                let was = l.connected;
                l.observe()?;
                if !was && l.wait && l.connected && l.is_pty() {
                    // pyserial flushes input after opening the slave.
                    ready = Instant::now() + Duration::from_millis(100);
                }
            }
            if links.iter().all(|l| !l.wait || l.connected) && Instant::now() >= ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(links)
    }

    #[cfg(unix)]
    fn is_pty(&self) -> bool {
        matches!(self.socket, Some(Socket::Pty(_)))
    }

    #[cfg(not(unix))]
    fn is_pty(&self) -> bool {
        false
    }

    fn connection(&mut self, up: bool) {
        if self.connected == up {
            return;
        }
        self.connected = up;
        self.draining = false;
        if !up {
            self.drop_pending();
            if let Some(Socket::Tcp(_, stream)) = &mut self.socket {
                *stream = None;
            }
        }
        eprintln!(
            "{}: peer {}",
            label(self.port),
            if up { "connected" } else { "disconnected" }
        );
    }

    fn drop_pending(&mut self) {
        self.dropped += self.pending.len() as u64;
        self.pending.clear();
    }

    pub fn observe(&mut self) -> Result<(), String> {
        if !self.draining
            && let Some(Socket::Tcp(_, Some(peer))) = &self.socket
        {
            // Detect EOF while waiting for other ports, without consuming input.
            match peer.peek(&mut [0; 1]) {
                Ok(0) => self.connection(false),
                Err(e) if !retry(&e) => self.connection(false),
                _ => {}
            }
            // Let the session record DTR low before accepting a replacement peer.
            if self.port == USB && !self.connected {
                return Ok(());
            }
        }
        match &mut self.socket {
            None => {}
            #[cfg(unix)]
            Some(Socket::Pty(_)) if self.draining => {}
            #[cfg(unix)]
            Some(Socket::Pty(p)) => {
                let up = p.connected().map_err(|e| e.to_string())?;
                self.connection(up);
            }
            Some(Socket::Tcp(listener, stream)) => {
                // Bound the work even if clients keep connecting.
                for _ in 0..16 {
                    match listener.accept() {
                        Ok((s, _)) if stream.is_none() => {
                            s.set_nonblocking(true)
                                .and_then(|_| s.set_nodelay(true))
                                .map_err(|e| e.to_string())?;
                            *stream = Some(s);
                        }
                        Ok(_) => {}
                        Err(e) if retry(&e) => break,
                        Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => continue,
                        Err(e) => return Err(format!("{}: {e}", label(self.port))),
                    }
                }
                let up = stream.is_some();
                self.connection(up);
            }
        }
        Ok(())
    }

    pub fn sync_dtr(
        &mut self,
        session: &mut Session,
        board: &mut dyn CliBoard,
    ) -> Result<(), String> {
        if self.port == USB {
            // CDC PSTN §6.3.12: DTR declares the terminal ready independently of VBUS.
            let high = if self.socket.is_some() {
                self.connected
            } else {
                board
                    .usb()
                    .is_some_and(|h| h.status() == mimop_core::usb::Status::Ready)
            };
            if self.dtr != Some(high) {
                session.push_host_input(board, Action::Usb(UsbInput::Dtr(high)))?;
                self.dtr = Some(high);
            }
        }
        Ok(())
    }
    /// The session dropped the first `n` bytes it kept for `port`.
    pub fn pruned(&mut self, port: u8, n: usize) {
        if self.port != port {
            return;
        }
        if port == USB {
            self.usb_cursor -= n;
        } else {
            self.pruned += n;
        }
    }
    /// The UART whose TX this link has passed on, but the session still holds.
    pub fn kept_uart(&self) -> Option<u8> {
        (self.keep && self.port != USB).then_some(self.port)
    }
    fn usb_output(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.output(&bytes[self.usb_cursor..])?;
        self.usb_cursor = bytes.len();
        Ok(())
    }
    pub fn transmit(&mut self, session: &mut Session<'_>) -> Result<(), String> {
        if self.port == USB {
            self.usb_output(session.usb_tx())
        } else if self.keep {
            self.output(session.uart_tx(self.port))
        } else {
            self.output(&session.take_uart_tx(self.port))
        }
    }

    fn output(&mut self, all: &[u8]) -> Result<(), String> {
        let bytes = if self.keep {
            &all[self.total - self.pruned..]
        } else {
            all
        };
        for (path, f) in &mut self.files {
            f.write_all(bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        self.total += bytes.len();
        self.flush();
        if self.connected && !self.draining {
            let n = bytes.len().min(1024 * 1024 - self.pending.len());
            self.pending.extend(&bytes[..n]);
            self.dropped += (bytes.len() - n) as u64;
            self.flush();
        }
        Ok(())
    }

    fn flush(&mut self) {
        while !self.pending.is_empty() {
            let data = self.pending.as_slices().0;
            let result = match &mut self.socket {
                Some(Socket::Tcp(_, Some(s))) => s.write(data),
                #[cfg(unix)]
                Some(Socket::Pty(p)) => p.master.write(data),
                _ => break,
            };
            match result {
                Err(e) if retry(&e) => break,
                Err(_) | Ok(0) => {
                    // A failed write says nothing about buffered input.
                    self.draining = true;
                    self.drop_pending();
                    break;
                }
                Ok(n) => {
                    self.pending.drain(..n);
                }
            }
        }
    }

    pub fn read(
        &mut self,
        session: &mut Session<'_>,
        board: &mut dyn CliBoard,
    ) -> Result<(), String> {
        let port = self.port;
        self.sync_dtr(session, board)?;
        if !self.connected
            || if port == USB {
                session.usb_pending()
            } else {
                session.uart_input_pending(port, HOST_SOURCE)
            }
        {
            return Ok(());
        }
        let mut buf = [0; 4096];
        // Leave excess input with the peer. Every byte read is then part of the board snapshot.
        let limit = if port == USB {
            board
                .usb()
                .ok_or("no USB connector")?
                .send_capacity()
                .min(buf.len())
        } else {
            buf.len()
        };
        if limit == 0 {
            return Ok(());
        }
        let buf = &mut buf[..limit];
        let result = match &mut self.socket {
            Some(Socket::Tcp(_, Some(s))) => s.read(buf),
            #[cfg(unix)]
            Some(Socket::Pty(p)) => p.master.read(buf),
            _ => return Ok(()),
        };
        match result {
            Err(e) if retry(&e) => {}
            Err(_) | Ok(0) => {
                self.connection(false);
                self.sync_dtr(session, board)?;
            }
            Ok(n) => {
                session.push_host_input(
                    board,
                    if port == USB {
                        Action::Usb(UsbInput::Serial(buf[..n].to_vec()))
                    } else {
                        Action::Uart {
                            port,
                            bytes: buf[..n].to_vec(),
                            baud: None,
                        }
                    },
                )?;
            }
        }
        Ok(())
    }

    pub fn finish(links: &mut [Self], tx: &[Vec<u8>; 8], usb: &[u8]) -> Result<[usize; 2], String> {
        let mut totals = [tx[0].len(), tx[1].len()];
        for l in &mut *links {
            if l.port == USB {
                l.usb_output(usb)?;
            } else {
                l.output(&tx[l.port as usize])?;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while links.iter().any(|l| !l.pending.is_empty()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            for l in &mut *links {
                l.flush();
            }
        }
        for l in links {
            #[cfg(unix)]
            if l.connected
                && let Some(Socket::Pty(p)) = &l.socket
            {
                l.dropped += p
                    .unread(deadline)
                    .map_err(|e| format!("{}: {e}", label(l.port)))?;
            }
            if let Some(total) = totals.get_mut(l.port as usize) {
                *total = l.total;
            }
            l.dropped += l.pending.len() as u64;
            if l.dropped > 0 {
                eprintln!(
                    "{}: {} bytes dropped, the peer did not read them",
                    label(l.port),
                    l.dropped
                );
            }
        }
        Ok(totals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn bounded_output() {
        let dir = mimop_testkit::scratch::ScratchDir::new("backpressure");
        let path = dir.join("slave");
        let mut link = Link {
            socket: Some(Socket::Pty(pty::Pty::open(0, Some(&path)).unwrap())),
            ..Link::default()
        };
        link.output(b"absent").unwrap();
        assert!(link.pending.is_empty());
        let peer = File::open(path).unwrap();
        link.observe().unwrap();
        for _ in 0..512 {
            link.output(&[42; 4096]).unwrap();
        }
        assert!(link.dropped > 0);
        assert!(link.pending.len() <= 1024 * 1024);
        let unread = link.dropped + link.pending.len() as u64;
        drop(peer);
        // HUP can arrive after close when other tests are spawning processes.
        let deadline = Instant::now() + Duration::from_secs(1);
        while link.connected && Instant::now() < deadline {
            link.observe().unwrap();
            if link.connected {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert!(link.pending.is_empty());
        assert_eq!(link.dropped, unread);
    }

    #[test]
    fn output_continues_after_the_session_drops_its_beginning() {
        let dir = mimop_testkit::scratch::ScratchDir::new("pruned");
        let path = dir.join("log");
        let mut link = Link {
            keep: true,
            files: vec![(path.clone(), File::create(&path).unwrap())],
            ..Link::default()
        };
        assert_eq!(link.kept_uart(), Some(0));
        link.output(b"abcd").unwrap();
        link.pruned(USB, 2);
        link.pruned(1, 2);
        link.pruned(0, 3);
        link.output(b"def").unwrap();
        let mut tx: [Vec<u8>; 8] = Default::default();
        tx[0] = b"defg".to_vec();
        let totals = Link::finish(&mut [link], &tx, &[]).unwrap();
        assert_eq!(totals[0], 7);
        assert_eq!(std::fs::read(path).unwrap(), b"abcdefg");
    }

    #[cfg(unix)]
    #[test]
    fn unread_output_at_the_end() {
        for size in [7, 256 * 1024] {
            let dir = mimop_testkit::scratch::ScratchDir::new("unread");
            let path = dir.join("slave");
            let mut link = Link {
                socket: Some(Socket::Pty(pty::Pty::open(0, Some(&path)).unwrap())),
                ..Link::default()
            };
            let _peer = File::open(path).unwrap();
            link.observe().unwrap();
            link.output(&vec![42; size]).unwrap();
            assert_eq!(link.dropped, 0);
            let mut links = [link];
            Link::finish(&mut links, &Default::default(), &[]).unwrap();
            assert_eq!(links[0].dropped, size as u64);
        }
    }

    #[cfg(unix)]
    #[test]
    fn slow_reader_at_the_end() {
        let dir = mimop_testkit::scratch::ScratchDir::new("slow");
        let path = dir.join("slave");
        let mut link = Link {
            socket: Some(Socket::Pty(pty::Pty::open(0, Some(&path)).unwrap())),
            ..Link::default()
        };
        let mut peer = File::open(path).unwrap();
        link.observe().unwrap();
        link.output(b"last").unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            let mut bytes = [0; 4];
            peer.read_exact(&mut bytes).unwrap();
            bytes
        });
        let mut links = [link];
        Link::finish(&mut links, &Default::default(), &[]).unwrap();
        assert_eq!(links[0].dropped, 0);
        drop(links);
        assert_eq!(&reader.join().unwrap(), b"last");
    }

    #[cfg(unix)]
    #[test]
    fn write_failure_keeps_reader() {
        let mut pty = pty::Pty::open(0, None).unwrap();
        pty.master = File::open("/dev/null").unwrap();
        let mut link = Link {
            socket: Some(Socket::Pty(pty)),
            connected: true,
            ..Link::default()
        };
        link.output(b"lost").unwrap();
        assert!(link.connected);
        link.output(b"ignored").unwrap();
        assert_eq!(link.dropped, 4);
        assert!(link.pending.is_empty());
    }

    #[test]
    fn endpoints() {
        for value in ["pty", "pty:link,nowait", "tcp:0", "file:out"] {
            assert!(Spec::usb(value).is_ok());
        }
        assert!(Spec::usb("0=pty").is_err());
        for s in [
            "8=pty",
            "0=pty:",
            "0=file:",
            "0=tcp:65536",
            "0=tcp:",
            "0=foo",
            "0=pty,wait",
            "-1=pty",
        ] {
            assert!(s.parse::<Spec>().is_err(), "{s}");
        }
        let spec = "uart7=file:a=b,nowait".parse::<Spec>().unwrap();
        assert_eq!(spec.port, 7);
        assert!(
            matches!(spec.kind, Kind::File(path) if path == std::path::Path::new("a=b,nowait"))
        );
        assert!("0=tcp:0,nowait".parse::<Spec>().unwrap().nowait);
    }
}
