use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{Mode, OFlags, fcntl_setfl, open},
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{OptionalActions, tcgetattr, tcsetattr},
};
use std::{
    fs::{self, File},
    io,
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::{Path, PathBuf},
};

pub struct Pty {
    pub master: File,
    slave: PathBuf,
    link: Option<PathBuf>,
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
            if path.is_symlink() && !path.try_exists()? {
                fs::remove_file(path)
                    .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            }
            symlink(&slave, path)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            eprintln!("uart{port}: pty {} ({})", slave.display(), path.display());
        } else {
            eprintln!("uart{port}: pty {}", slave.display());
        }
        Ok(Self {
            master: master.into(),
            slave,
            link: link.map(Path::to_owned),
        })
    }

    pub fn connected(&self) -> io::Result<bool> {
        let mut fds = [PollFd::new(&self.master, PollFlags::IN)];
        poll(&mut fds, Some(&Default::default()))?;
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
