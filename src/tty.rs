//! Reading a secret from a terminal without echo (`predatarr create-user` and friends).
//!
//! What the `rpassword` crate did for one call site: switch the terminal's `ECHO` flag off, read one
//! line, switch it back. Input comes from a private duplicate of the descriptor, one byte at a time
//! into a zeroizing buffer, so no stdio buffer keeps a copy of the secret.
//!
//! Known limit, shared with the crate it replaces: a Ctrl-C while the prompt is open ends the process
//! with the terminal still silent (`stty echo` or `reset` brings it back).

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};

use nix::sys::termios::{self, LocalFlags, SetArg, Termios};
use zeroize::Zeroizing;

/// Turns echo off for its lifetime and puts the saved settings back when dropped, on every path.
struct EchoOff<'a> {
    fd: BorrowedFd<'a>,
    saved: Termios,
}

impl<'a> EchoOff<'a> {
    fn new(fd: BorrowedFd<'a>) -> io::Result<Self> {
        let saved = termios::tcgetattr(fd).map_err(io::Error::from)?;
        let mut quiet = saved.clone();
        quiet.local_flags.remove(LocalFlags::ECHO);
        // The user's own Enter is still shown, so the next output starts on a new line.
        quiet.local_flags.insert(LocalFlags::ECHONL);
        termios::tcsetattr(fd, SetArg::TCSANOW, &quiet).map_err(io::Error::from)?;
        Ok(Self { fd, saved })
    }
}

impl Drop for EchoOff<'_> {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(self.fd, SetArg::TCSANOW, &self.saved);
    }
}

/// One line from the terminal behind `fd`, echo off, without its line ending. At most `max` bytes:
/// a longer line is an error, not a truncation. The input must be UTF-8.
pub fn read_secret(fd: impl AsFd, max: usize) -> io::Result<Zeroizing<String>> {
    let fd = fd.as_fd();
    let _echo = EchoOff::new(fd)?;
    let mut input = File::from(fd.try_clone_to_owned()?);
    let mut line = Zeroizing::new(Vec::with_capacity(64));
    let mut byte = [0u8; 1];
    loop {
        match input.read(&mut byte) {
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => {
                if line.len() >= max {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "the input is too long"));
                }
                line.push(byte[0]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    let text = std::str::from_utf8(&line).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))?;
    Ok(Zeroizing::new(text.to_owned()))
}

/// Shows `prompt` on standard error and reads the answer from standard input without echo.
pub fn prompt_secret(prompt: &str, max: usize) -> io::Result<Zeroizing<String>> {
    let mut err = io::stderr().lock();
    write!(err, "{prompt}")?;
    err.flush()?;
    drop(err);
    read_secret(io::stdin(), max)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;

    use nix::pty::openpty;

    use super::*;

    /// A pseudo-terminal pair, as a person at a terminal would have: (their keyboard and screen, the program's terminal).
    fn terminal() -> (File, OwnedFd) {
        let pty = openpty(None, None).expect("a pseudo-terminal");
        (File::from(pty.master), pty.slave)
    }

    fn echo_is_on(fd: &OwnedFd) -> bool {
        termios::tcgetattr(fd).unwrap().local_flags.contains(LocalFlags::ECHO)
    }

    #[test]
    fn reads_a_line_without_echoing_it_and_restores_the_terminal() {
        let (mut person, slave) = terminal();
        assert!(echo_is_on(&slave));
        // The person types once echo is off, as at a real prompt (typed earlier it would have been echoed).
        let probe = slave.try_clone().unwrap();
        let mut keyboard = person.try_clone().unwrap();
        let typing = std::thread::spawn(move || {
            while echo_is_on(&probe) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            keyboard.write_all(b"hunter2 \xc3\xa4\n").unwrap();
        });
        let secret = read_secret(&slave, 64).unwrap();
        typing.join().unwrap();
        assert_eq!(*secret, "hunter2 ä");
        assert!(echo_is_on(&slave), "echo is back on");
        // What the person saw on screen: the Enter, never the secret.
        let mut screen = [0u8; 64];
        let n = person.read(&mut screen).unwrap();
        let shown = String::from_utf8_lossy(&screen[..n]).into_owned();
        assert!(!shown.contains("hunter2"), "echoed: {shown:?}");
    }

    #[test]
    fn a_line_over_the_limit_is_refused_and_echo_is_restored() {
        let (mut person, slave) = terminal();
        person.write_all(b"0123456789\n").unwrap();
        let err = read_secret(&slave, 5).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(echo_is_on(&slave));
    }

    #[test]
    fn input_that_is_not_utf8_is_refused() {
        let (mut person, slave) = terminal();
        person.write_all(b"\xff\xfe\n").unwrap();
        assert_eq!(read_secret(&slave, 16).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_descriptor_that_is_no_terminal_is_an_error() {
        let file = File::open("/dev/null").unwrap();
        assert!(read_secret(&file, 16).is_err());
    }
}
