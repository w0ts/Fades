//! A TLS handshake with an end: the other side may be anyone on the network,
//! so neither its silence nor a byte now and then may hold the thread past
//! the limit, nor past the moment the server is told to stop.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use rustls::{ConnectionCommon, SideData};

/// How long one wait on the socket lasts before the limit and the stop are
/// looked at again.
const LOOK: Duration = Duration::from_millis(200);

/// Runs the handshake of `conn` over `sock` to its end. Fails with
/// `TimedOut` once `limit` has passed in all, and with `ConnectionAborted`
/// once `stopped` says so. The socket then has its own timeouts again.
pub fn complete<S: SideData>(
    conn: &mut ConnectionCommon<S>,
    sock: &TcpStream,
    limit: Duration,
    stopped: &dyn Fn() -> bool,
) -> io::Result<()> {
    let (read, write) = (sock.read_timeout()?, sock.write_timeout()?);
    let mut bounded = Bounded {
        sock,
        until: Instant::now() + limit,
        stopped,
    };
    while conn.is_handshaking() {
        conn.complete_io(&mut bounded)?;
    }
    sock.set_read_timeout(read)?;
    sock.set_write_timeout(write)
}

/// The socket while the handshake runs: each read and write waits for what
/// is left of the limit at most, a short while at a time.
struct Bounded<'a> {
    sock: &'a TcpStream,
    until: Instant,
    stopped: &'a dyn Fn() -> bool,
}

impl Bounded<'_> {
    /// How long the next wait may last.
    fn turn(&self) -> io::Result<Duration> {
        if (self.stopped)() {
            return Err(io::Error::new(ErrorKind::ConnectionAborted, "stopping"));
        }
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                ErrorKind::TimedOut,
                "the secure handshake took too long",
            ));
        }
        Ok(left.min(LOOK))
    }

    fn wait<T>(
        &self,
        timeout: fn(&TcpStream, Option<Duration>) -> io::Result<()>,
        mut step: impl FnMut(&TcpStream) -> io::Result<T>,
    ) -> io::Result<T> {
        loop {
            timeout(self.sock, Some(self.turn()?))?;
            match step(self.sock) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                done => return done,
            }
        }
    }
}

impl Read for Bounded<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.wait(TcpStream::set_read_timeout, |mut sock| sock.read(buf))
    }
}

impl Write for Bounded<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.wait(TcpStream::set_write_timeout, |mut sock| sock.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut sock = self.sock;
        sock.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let theirs = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (listener.accept().unwrap().0, theirs)
    }

    fn server() -> rustls::ServerConnection {
        let identity = crate::Identity::generate().unwrap();
        crate::tls::server_connection(&identity, &[]).unwrap()
    }

    #[test]
    fn a_byte_now_and_then_does_not_hold_the_handshake_past_its_limit() {
        let (ours, mut theirs) = pair();
        let over = Arc::new(AtomicBool::new(false));
        let ended = Arc::clone(&over);
        // The start of a long record that never ends.
        let dripping = std::thread::spawn(move || {
            let _ = theirs.write_all(&[22, 3, 1, 0x3f, 0xff]);
            while !ended.load(Ordering::Relaxed) {
                let _ = theirs.write_all(&[1]);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let began = Instant::now();
        let limit = Duration::from_millis(600);
        let result = complete(&mut server(), &ours, limit, &|| false);
        over.store(true, Ordering::Relaxed);
        dripping.join().unwrap();
        assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
        assert!(began.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_stop_ends_the_handshake_with_a_silent_peer() {
        let (ours, _theirs) = pair();
        let began = Instant::now();
        let stopped = || began.elapsed() > Duration::from_millis(100);
        let result = complete(&mut server(), &ours, Duration::from_secs(30), &stopped);
        assert_eq!(result.unwrap_err().kind(), ErrorKind::ConnectionAborted);
        assert!(began.elapsed() < Duration::from_secs(3));
    }
}
