//! The child of this crate's tests: what the server's `main` does with the argument
//! of the child, alone; and the probe of its confinement, which takes the child's own
//! steps and then tries one of the acts below, which the steps should have closed.

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if let Some(ended) = fvoci_pdf_text::run_if_probe(acts::act) {
        return code(&ended);
    }
    match fvoci_pdf_text::run_if_child() {
        Some(ended) => code(&ended),
        None => ExitCode::from(64),
    }
}

/// How the child ends.
fn code(ended: &Result<(), fvoci_pdf_text::ChildError>) -> ExitCode {
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(_failed) => ExitCode::from(2),
    }
}

/// The acts of the probe (`tests/pdf_text/confinement.rs` says what closes each).
#[cfg(target_os = "linux")]
mod acts {
    use std::io;
    use std::net::{SocketAddr, TcpStream, UdpSocket};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::parent_id;
    use std::time::Duration;

    /// Does the act `name` on `argument`.
    pub(crate) fn act(name: &str, argument: &str) -> io::Result<()> {
        match name {
            "environ" => std::fs::read(format!("/proc/{}/environ", parent_id())).map(drop),
            "read" => std::fs::read(argument).map(drop),
            "unlink" => std::fs::remove_file(argument),
            "chmod" => std::fs::set_permissions(argument, PermissionsExt::from_mode(0o600)),
            "utime" => utime(argument),
            "tcp" => {
                TcpStream::connect_timeout(&address(argument)?, Duration::from_secs(5)).map(drop)
            }
            "udp" => {
                let socket = UdpSocket::bind("127.0.0.1:0")?;
                socket.send_to(b"probe", address(argument)?).map(drop)
            }
            "fork" => std::process::Command::new("/bin/true").status().map(drop),
            // A descriptor the shell that became the probe opened as 9, without
            // close-on-exec.
            "fd" => std::fs::symlink_metadata("/proc/self/fd/9").map(drop),
            "kill" => signal_the_parent(),
            "prlimit" => limit_the_parent(argument),
            other => Err(io::Error::other(format!("no act {other}"))),
        }
    }

    /// Sets the times of the file at `path`, by its path.
    fn utime(path: &str) -> io::Result<()> {
        let second = rustix::fs::Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        };
        let times = rustix::fs::Timestamps {
            last_access: second,
            last_modification: second,
        };
        let flags = rustix::fs::AtFlags::empty();
        Ok(rustix::fs::utimensat(rustix::fs::CWD, path, &times, flags)?)
    }

    /// Signal 0 to the parent: whether a signal would be let through, sending none.
    fn signal_the_parent() -> io::Result<()> {
        Ok(rustix::process::test_kill_process(parent()?)?)
    }

    /// Sets the parent's limit of core files to `argument`'s, `current maximum` (each a
    /// number or `inf`): the parent's own values, so that nothing changes if it is let
    /// through.
    fn limit_the_parent(argument: &str) -> io::Result<()> {
        let mut values = argument.split(' ').map(|value| match value {
            "inf" => Ok(None),
            number => number.parse().map(Some).map_err(io::Error::other),
        });
        let mut next = || {
            values
                .next()
                .unwrap_or(Err(io::ErrorKind::InvalidInput.into()))
        };
        let limit = rustix::process::Rlimit {
            current: next()?,
            maximum: next()?,
        };
        let core = rustix::process::Resource::Core;
        rustix::process::prlimit(Some(parent()?), core, limit)?;
        Ok(())
    }

    /// The parent's process id.
    fn parent() -> io::Result<rustix::process::Pid> {
        let parent = i32::try_from(parent_id()).map_err(io::Error::other)?;
        rustix::process::Pid::from_raw(parent).ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// The address in `argument`.
    fn address(argument: &str) -> io::Result<SocketAddr> {
        argument.parse().map_err(io::Error::other)
    }
}
