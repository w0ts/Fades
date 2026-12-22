//! The embedded Overbridge helper (dn2d) writes its own notes to the
//! process's standard error (`dn2d [  12.345] IN lost 2 block(s) …`). They
//! belong in Fades.log: standard error goes through a pipe, a thread puts
//! dn2d's lines in the log and passes every other line on to where
//! standard error went before (the terminal, the console logger's lines).

use std::io::{BufRead, BufReader, Write};

/// What a line of standard error is: one of dn2d's notes (its text, the
/// time stamp taken off), or anything else.
pub fn dn2d_note(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("dn2d [")?;
    let (_, text) = rest.split_once("] ")?;
    Some(text)
}

/// Sends standard error through the pipe and starts the thread. Once per
/// process; a failure leaves standard error as it was and says why.
pub fn capture() {
    if let Err(e) = try_capture() {
        log::warn!("Overbridge (dn2d): its notes stay out of the log: {e}");
    }
}

fn try_capture() -> std::io::Result<()> {
    use std::os::fd::AsFd;
    let before = rustix::io::dup(std::io::stderr().as_fd())?;
    let (reader, writer) = std::io::pipe()?;
    rustix::stdio::dup2_stderr(writer.as_fd())?;
    drop(writer);
    let mut passed = std::fs::File::from(before);
    std::thread::Builder::new()
        .name("stderr to log".into())
        .spawn(move || {
            // Never stops reading while standard error is open (any byte
            // goes, not only UTF-8): a writer must never find the pipe
            // closed or full.
            let mut reader = BufReader::new(reader);
            let mut bytes = Vec::new();
            loop {
                bytes.clear();
                match reader.read_until(b'\n', &mut bytes) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
                let line = String::from_utf8_lossy(&bytes);
                let line = line.trim_end_matches(['\n', '\r']);
                match dn2d_note(line) {
                    Some(text) => log::info!("Overbridge (dn2d): {text}"),
                    None => {
                        writeln!(passed, "{line}").ok();
                    }
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dn2d_s_notes_are_known_by_their_prefix() {
        assert_eq!(
            dn2d_note("dn2d [  12.345] IN lost 2 block(s): the ring moved"),
            Some("IN lost 2 block(s): the ring moved")
        );
        assert_eq!(
            dn2d_note("dn2d [   0.100] OUT queue dry 1.3 ms: the DN2 filled the gap"),
            Some("OUT queue dry 1.3 ms: the DN2 filled the gap")
        );
        assert_eq!(dn2d_note("[INFO] something else"), None);
        assert_eq!(dn2d_note("dn2d: a start error"), None);
    }
}
