use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{Mode, OFlags, fcntl_setfl, open},
    io::retry_on_intr,
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{OptionalActions, tcgetattr, tcsetattr},
};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub struct Pty {
    pub master: File,
    slave: PathBuf,
    link: Option<PathBuf>,
}

fn create_link(path: &Path, slave: &Path) -> io::Result<()> {
    if path.is_symlink() {
        let target = fs::read_link(path)?;
        // A previous master may have had the same slave number.
        if target != slave && path.try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "points to {}; remove the link if no other run uses it",
                    target.display()
                ),
            ));
        }
        fs::remove_file(path)?;
    }
    symlink(slave, path)
}

impl Pty {
    pub fn open(port: u8, link: Option<&Path>) -> io::Result<Self> {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        fcntl_setfl(&master, OFlags::NONBLOCK)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let slave = PathBuf::from(std::ffi::OsStr::from_bytes(name.as_bytes()));
        {
            let fd = open(&slave, OFlags::RDWR | OFlags::NOCTTY, Mode::empty())?;
            let mut raw = tcgetattr(&fd)?;
            raw.make_raw();
            tcsetattr(&fd, OptionalActions::Now, &raw)?;
        }
        if let Some(path) = link {
            create_link(path, &slave)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            eprintln!(
                "{}: pty {} ({})",
                super::label(port),
                slave.display(),
                path.display()
            );
        } else {
            eprintln!("{}: pty {}", super::label(port), slave.display());
        }
        Ok(Self {
            master: master.into(),
            slave,
            link: link.map(Path::to_owned),
        })
    }

    pub fn unread(&self, deadline: Instant) -> io::Result<u64> {
        let mut slave = File::from(open(
            &self.slave,
            OFlags::RDONLY | OFlags::NOCTTY | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let mut empty_since = None;
        let mut unread = 0;
        let mut buf = [0; 4096];
        loop {
            // The flip buffer can refill an empty line discipline asynchronously.
            if rustix::io::ioctl_fionread(&slave)? == 0 {
                if empty_since.get_or_insert_with(Instant::now).elapsed()
                    > Duration::from_millis(20)
                {
                    return Ok(unread);
                }
            } else {
                empty_since = None;
                if Instant::now() >= deadline {
                    match slave.read(&mut buf) {
                        Ok(0) => return Ok(unread),
                        Ok(n) => unread += n as u64,
                        Err(e) if super::retry(&e) => {}
                        Err(e) => return Err(e),
                    }
                    continue;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn connected(&self) -> io::Result<bool> {
        let mut fds = [PollFd::new(&self.master, PollFlags::IN)];
        // Even a poll that does not wait fails while a signal is pending.
        retry_on_intr(|| poll(&mut fds, Some(&Default::default())))?;
        // A peer that wrote and closed already still has input to read.
        let events = fds[0].revents();
        Ok(!events.contains(PollFlags::HUP) || events.contains(PollFlags::IN))
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if let Some(path) = &self.link
            && fs::read_link(path).ok().as_ref() == Some(&self.slave)
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::Relaxed, mpsc};

    // Ctrl-C can arrive during any system call of the running emulator.
    #[test]
    fn signals_do_not_break_the_connection_check() {
        let seen = Arc::new(AtomicBool::new(false));
        signal_hook::flag::register(libc::SIGUSR1, seen.clone()).unwrap();
        let pty = Pty::open(0, None).unwrap();
        let _idle_peer = File::open(&pty.slave).unwrap();
        let (done, stop) = mpsc::channel::<()>();
        // SAFETY: the scope ends before this thread does, and the signal has a handler.
        let thread = unsafe { libc::pthread_self() } as usize;
        std::thread::scope(|s| {
            s.spawn(move || {
                while stop.try_recv() == Err(mpsc::TryRecvError::Empty) {
                    unsafe { libc::pthread_kill(thread as libc::pthread_t, libc::SIGUSR1) };
                }
            });
            while !seen.load(Relaxed) {
                std::thread::yield_now();
            }
            let result = (0..10_000).try_for_each(|_| pty.connected().map(drop));
            drop(done);
            result.unwrap();
        });
    }

    #[test]
    fn stale_links() {
        let dir = mimop_testkit::scratch::ScratchDir::new("links");
        let path = dir.join("peer");
        let slave = dir.join("slave");
        let other = dir.join("other");
        fs::write(&slave, []).unwrap();
        fs::write(&other, []).unwrap();
        for target in [dir.join("missing"), slave.clone()] {
            symlink(target, &path).unwrap();
            create_link(&path, &slave).unwrap();
            assert_eq!(fs::read_link(&path).unwrap(), slave);
            fs::remove_file(&path).unwrap();
        }
        symlink(&other, &path).unwrap();
        let error = create_link(&path, &slave).unwrap_err().to_string();
        assert!(
            error.contains(other.to_str().unwrap()) && error.contains("if no other run uses it")
        );
        assert_eq!(fs::read_link(&path).unwrap(), other);
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"keep").unwrap();
        assert!(create_link(&path, &slave).is_err());
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
}
