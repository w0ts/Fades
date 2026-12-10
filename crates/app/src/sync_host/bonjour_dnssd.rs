//! Local network discovery for Fades Sync on iOS, through the system's own
//! DNS-SD service (`dns_sd.h`, the C interface of Bonjour): advertises
//! `_fades-bep._tcp` with the listen port and the device ID, browses for
//! the same service, resolves each instance and looks up its addresses.
//! It is the node's [`MdnsTransport`] there; `mdns-sd` (desktop) sends raw
//! multicast, which iOS allows only with an entitlement the app lacks.
//!
//! Why this interface: it goes through the system's responder, so it needs
//! only `NSBonjourServices` and the local network permission; it is not
//! deprecated (the Foundation `NSNetService` classes are, and need a run
//! loop); it needs no new crate (the Network framework has no binding in
//! the dependency tree); and it reports a refused permission plainly
//! (`kDNSServiceErr_PolicyDenied`).
//!
//! One connection to the system carries every operation. It is read only by
//! [`MdnsSession::next`], on the node's mDNS thread, with a `poll` on its
//! socket: the callbacks run inside that call, on that thread, and only
//! record what they heard in a [`Book`]; operations are started and stopped
//! after it. Dropping the session (the node stops) closes the connection,
//! which ends the advertisement and every operation. When the connection
//! breaks (for example after iOS suspended the app in the background), it is
//! opened again a few seconds later; while access is refused, every
//! [`DENIED_RETRY`].

#![allow(
    unsafe_code,
    reason = "the system's DNS-SD service is a C interface: its calls, its callbacks and the wait on its socket"
)]

use std::ffi::{CStr, CString, c_char, c_int, c_short, c_uint, c_void};
use std::net::IpAddr;
use std::ptr::null;
use std::time::{Duration, Instant};

use fades_bep::mdns::{Advert, Found, MdnsSession, MdnsTransport};
use fades_bep::{Error, Result};

use super::bonjour::{self, Book, DENIED_RETRY, Lookup, REGTYPE, RETRY, Service};

/// A `DNSServiceRef`: the connection, or one operation on it.
type Ref = *mut c_void;

const FLAG_ADD: u32 = 0x2;
const FLAG_SHARE_CONNECTION: u32 = 0x4000;
const PROTOCOL_IPV4_AND_IPV6: u32 = 0x3;
const POLLIN: c_short = 0x1;
/// `POLLERR | POLLHUP | POLLNVAL`.
const POLL_BROKEN: c_short = 0x8 | 0x10 | 0x20;
/// Answers read in one wait at most, so the node's loop keeps turning.
const MAX_PER_WAIT: usize = 64;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

type RegisterReply =
    extern "C" fn(Ref, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type BrowseReply =
    extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type ResolveReply = extern "C" fn(
    Ref,
    u32,
    u32,
    i32,
    *const c_char,
    *const c_char,
    u16,
    u16,
    *const u8,
    *mut c_void,
);
type AddressReply =
    extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_void, u32, *mut c_void);

unsafe extern "C" {
    fn DNSServiceCreateConnection(sd: *mut Ref) -> i32;
    fn DNSServiceRefSockFD(sd: Ref) -> c_int;
    fn DNSServiceProcessResult(sd: Ref) -> i32;
    fn DNSServiceRefDeallocate(sd: Ref);
    fn DNSServiceRegister(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port_network_order: u16,
        txt_len: u16,
        txt: *const c_void,
        callback: RegisterReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceBrowse(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        regtype: *const c_char,
        domain: *const c_char,
        callback: BrowseReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceResolve(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        callback: ResolveReply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceGetAddrInfo(
        sd: *mut Ref,
        flags: u32,
        interface: u32,
        protocol: u32,
        hostname: *const c_char,
        callback: AddressReply,
        context: *mut c_void,
    ) -> i32;
    fn poll(fds: *mut PollFd, nfds: c_uint, timeout: c_int) -> c_int;
}

/// The book a callback was given as its context.
///
/// # Safety
/// `context` is the session's book, alive as long as its connection; the
/// callbacks run only inside `DNSServiceProcessResult`, on the thread that
/// owns the session, while nothing else holds a reference to the book.
unsafe fn book_of<'a>(context: *mut c_void) -> &'a mut Book<Ref> {
    // SAFETY: see the function's contract.
    unsafe { &mut *context.cast::<Book<Ref>>() }
}

/// # Safety
/// `p` is null or a NUL-terminated string the system keeps for the call.
unsafe fn text(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: see the function's contract.
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

extern "C" fn on_register(
    _op: Ref,
    _flags: u32,
    code: i32,
    _name: *const c_char,
    _regtype: *const c_char,
    _domain: *const c_char,
    context: *mut c_void,
) {
    // SAFETY: the context is the session's book (see `book_of`).
    unsafe { book_of(context) }.top_level(code);
}

extern "C" fn on_browse(
    _op: Ref,
    flags: u32,
    interface: u32,
    code: i32,
    name: *const c_char,
    regtype: *const c_char,
    domain: *const c_char,
    context: *mut c_void,
) {
    // SAFETY: the context is the session's book (see `book_of`).
    let book = unsafe { book_of(context) };
    if code != 0 {
        book.top_level(code);
        return;
    }
    // SAFETY: the system passes its strings for the time of the call.
    let parts = unsafe { (text(name), text(regtype), text(domain)) };
    if let (Some(name), Some(regtype), Some(domain)) = parts {
        let service = Service {
            interface,
            name,
            regtype,
            domain,
        };
        book.browsed(flags & FLAG_ADD != 0, service);
    }
}

extern "C" fn on_resolve(
    op: Ref,
    _flags: u32,
    interface: u32,
    code: i32,
    _fullname: *const c_char,
    host: *const c_char,
    port_network_order: u16,
    txt_len: u16,
    txt: *const u8,
    context: *mut c_void,
) {
    // SAFETY: the context is the session's book (see `book_of`).
    let book = unsafe { book_of(context) };
    // SAFETY: the system passes its string for the time of the call.
    let host = unsafe { text(host) };
    let txt: &[u8] = if txt.is_null() {
        &[]
    } else {
        // SAFETY: the system passes `txt_len` bytes of TXT record.
        unsafe { std::slice::from_raw_parts(txt, usize::from(txt_len)) }
    };
    let port = u16::from_be(port_network_order);
    book.resolved(op, code, host.map(|host| (interface, host, port, txt)));
}

extern "C" fn on_address(
    op: Ref,
    flags: u32,
    _interface: u32,
    code: i32,
    _host: *const c_char,
    address: *const c_void,
    _ttl: u32,
    context: *mut c_void,
) {
    // SAFETY: the context is the session's book (see `book_of`).
    let book = unsafe { book_of(context) };
    let ip = if address.is_null() {
        None
    } else {
        // SAFETY: the system passes a whole `struct sockaddr` of its family.
        unsafe { read_sockaddr(address.cast::<u8>()) }
    };
    book.address(op, code, flags & FLAG_ADD != 0, ip);
}

/// # Safety
/// `p` points to a whole `struct sockaddr_in` or `sockaddr_in6`, or to a
/// `struct sockaddr` of another family (then only its first two bytes are
/// read).
unsafe fn read_sockaddr(p: *const u8) -> Option<IpAddr> {
    // SAFETY: every `struct sockaddr` starts with its length and family.
    let family = unsafe { *p.add(1) };
    let len = bonjour::sockaddr_len(family)?;
    // SAFETY: a socket address of this family is `len` bytes long.
    bonjour::ip_of_sockaddr(unsafe { std::slice::from_raw_parts(p, len) })
}

/// The node's mDNS transport on iOS.
#[derive(Debug, Default)]
pub(crate) struct Bonjour;

impl MdnsTransport for Bonjour {
    fn start(&self, advert: &Advert) -> Result<Box<dyn MdnsSession>> {
        let instance = CString::new(advert.device.short_text())
            .map_err(|e| Error::Config(format!("Bonjour: {e}")))?;
        let mut session = Session {
            instance,
            txt: bonjour::txt_record(advert.device, &advert.host_name),
            advertise: true,
            port: advert.port,
            main: None,
            book: Box::into_raw(Box::default()),
            opened: Instant::now(),
            retry_at: None,
        };
        session.open(Instant::now());
        Ok(Box::new(session))
    }

    fn browse(&self) -> Result<Box<dyn MdnsSession>> {
        let mut session = Session {
            instance: CString::default(),
            txt: Vec::new(),
            advertise: false,
            port: 0,
            main: None,
            book: Box::into_raw(Box::default()),
            opened: Instant::now(),
            retry_at: None,
        };
        session.open(Instant::now());
        Ok(Box::new(session))
    }
}

struct Session {
    instance: CString,
    txt: Vec<u8>,
    /// `false` for a session that only browses.
    advertise: bool,
    port: u16,
    /// The connection to the system; `None` while waiting to open it again.
    main: Option<Ref>,
    /// Owned (from `Box::into_raw`); given to the callbacks as their context.
    book: *mut Book<Ref>,
    opened: Instant,
    retry_at: Option<Instant>,
}

// SAFETY: the connection, its operations and the book are only ever used by
// the thread that owns the session (the node's mDNS thread), never shared.
unsafe impl Send for Session {}

impl Session {
    fn book(&mut self) -> &mut Book<Ref> {
        // SAFETY: the book lives until `drop`; callbacks touch it only
        // inside `DNSServiceProcessResult`, never while this borrow lives.
        unsafe { &mut *self.book }
    }

    fn context(&self) -> *mut c_void {
        self.book.cast::<c_void>()
    }

    /// Opens the connection, advertises and browses.
    fn open(&mut self, now: Instant) {
        self.opened = now;
        let mut main: Ref = std::ptr::null_mut();
        // SAFETY: `main` receives a new connection.
        let code = unsafe { DNSServiceCreateConnection(&raw mut main) };
        if code != 0 {
            self.start_again_later(code, now);
            return;
        }
        self.main = Some(main);
        let txt_len = u16::try_from(self.txt.len()).unwrap_or(0);
        let mut advert = main;
        // SAFETY: a copy of the open connection, with the share flag; the
        // strings and the TXT bytes outlive the call (the system copies them).
        let code = if self.advertise {
            unsafe {
                DNSServiceRegister(
                    &raw mut advert,
                    FLAG_SHARE_CONNECTION,
                    0,
                    self.instance.as_ptr(),
                    REGTYPE.as_ptr(),
                    null(),
                    null(),
                    self.port.to_be(),
                    txt_len,
                    self.txt.as_ptr().cast::<c_void>(),
                    on_register,
                    self.context(),
                )
            }
        } else {
            0
        };
        if code != 0 {
            self.start_again_later(code, now);
            return;
        }
        let mut browse = main;
        // SAFETY: as above.
        let code = unsafe {
            DNSServiceBrowse(
                &raw mut browse,
                FLAG_SHARE_CONNECTION,
                0,
                REGTYPE.as_ptr(),
                null(),
                on_browse,
                self.context(),
            )
        };
        if code != 0 {
            self.start_again_later(code, now);
        }
    }

    fn start_again_later(&mut self, code: i32, now: Instant) {
        self.book().start_failed(code);
        self.close();
        let wait = if self.book().denied() {
            DENIED_RETRY
        } else {
            RETRY
        };
        self.retry_at = Some(now + wait);
    }

    /// Closes the connection, which ends every operation on it.
    fn close(&mut self) {
        if let Some(main) = self.main.take() {
            // SAFETY: the connection is open; its operations go with it and
            // the book forgets them, so none is stopped twice.
            unsafe { DNSServiceRefDeallocate(main) };
        }
        self.book().closed();
    }

    /// Waits up to `wait` for answers and lets the callbacks take them.
    fn read(&mut self, main: Ref, wait: Duration) {
        // SAFETY: the connection is open.
        let fd = unsafe { DNSServiceRefSockFD(main) };
        if fd < 0 {
            self.book().broke();
            return;
        }
        let mut timeout = c_int::try_from(wait.as_millis()).unwrap_or(c_int::MAX);
        for _ in 0..MAX_PER_WAIT {
            let mut socket = PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            };
            // SAFETY: one valid `pollfd`.
            let ready = unsafe { poll(&raw mut socket, 1, timeout) };
            if ready <= 0 {
                return;
            }
            if socket.revents & POLLIN == 0 && socket.revents & POLL_BROKEN != 0 {
                self.book().broke();
                return;
            }
            // SAFETY: the connection is open and used only on this thread;
            // the callbacks get the book, which no borrow holds now.
            if unsafe { DNSServiceProcessResult(main) } != 0 {
                self.book().broke();
                return;
            }
            timeout = 0;
        }
    }

    /// Stops what is done, starts what is due, opens again when needed.
    fn tend(&mut self, now: Instant) {
        let Some(main) = self.main else {
            return;
        };
        if self.book().broken() {
            self.close();
            self.retry_at = Some(now + RETRY);
            return;
        }
        if self.book().denied() && now.saturating_duration_since(self.opened) >= DENIED_RETRY {
            self.close();
            self.open(now);
            return;
        }
        for op in self.book().finished(now) {
            // SAFETY: an operation of the open connection, stopped once.
            unsafe { DNSServiceRefDeallocate(op) };
        }
        for service in self.book().due(now) {
            self.resolve(main, &service, now);
        }
        for lookup in self.book().lookups() {
            self.look_up(main, &lookup, now);
        }
    }

    fn resolve(&mut self, main: Ref, service: &Service, now: Instant) {
        let (Ok(name), Ok(regtype), Ok(domain)) = (
            CString::new(service.name.as_str()),
            CString::new(service.regtype.as_str()),
            CString::new(service.domain.as_str()),
        ) else {
            return;
        };
        let mut op = main;
        // SAFETY: a copy of the open connection, with the share flag.
        let code = unsafe {
            DNSServiceResolve(
                &raw mut op,
                FLAG_SHARE_CONNECTION,
                service.interface,
                name.as_ptr(),
                regtype.as_ptr(),
                domain.as_ptr(),
                on_resolve,
                self.context(),
            )
        };
        if code == 0 {
            self.book().resolving(op, now);
        } else {
            self.book().start_failed(code);
        }
    }

    fn look_up(&mut self, main: Ref, lookup: &Lookup, now: Instant) {
        let Ok(host) = CString::new(lookup.host.as_str()) else {
            return;
        };
        let mut op = main;
        // SAFETY: a copy of the open connection, with the share flag.
        let code = unsafe {
            DNSServiceGetAddrInfo(
                &raw mut op,
                FLAG_SHARE_CONNECTION,
                lookup.interface,
                PROTOCOL_IPV4_AND_IPV6,
                host.as_ptr(),
                on_address,
                self.context(),
            )
        };
        if code == 0 {
            self.book().asking(op, lookup, now);
        } else {
            self.book().start_failed(code);
        }
    }
}

impl MdnsSession for Session {
    fn next(&mut self, wait: Duration) -> Option<Found> {
        if let Some(found) = self.book().next_found() {
            return Some(found);
        }
        let now = Instant::now();
        match self.main {
            Some(main) => self.read(main, wait),
            None => match self.retry_at {
                Some(at) if at > now => std::thread::sleep(wait.min(at - now)),
                _ => {
                    self.retry_at = None;
                    self.open(now);
                }
            },
        }
        self.tend(Instant::now());
        self.book().next_found()
    }

    fn denied(&self) -> bool {
        // SAFETY: the book lives until `drop`; no callback runs now.
        unsafe { &*self.book }.denied()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
        // SAFETY: made by `Box::into_raw` in `start`; the connection that
        // used it as context is closed.
        drop(unsafe { Box::from_raw(self.book) });
    }
}

#[cfg(test)]
mod tests {
    use fades_bep::DeviceId;
    use fades_bep::mdns::SystemMdns;

    use super::*;

    fn advert(n: u8, port: u16) -> Advert {
        Advert {
            device: DeviceId::from_bytes([n; 32]),
            port,
            host_name: format!("fades-bonjour-test-{n}"),
        }
    }

    /// Both ways on this Mac: the system's DNS-SD (as on iOS) and `mdns-sd`
    /// (as on desktops) find each other. Uses the real local network.
    #[test]
    #[ignore = "real local network: cargo test -p fades-app bonjour_dnssd -- --ignored"]
    fn the_system_service_and_mdns_sd_find_each_other() {
        let (ours, theirs) = (advert(0xA1, 40_001), advert(0xB2, 40_002));
        let mut system = Bonjour.start(&ours).unwrap();
        let mut desktop = SystemMdns.start(&theirs).unwrap();
        let (mut system_heard, mut desktop_heard) = (Vec::new(), Vec::new());
        let seen = |heard: &[Found], who: &Advert| {
            heard
                .iter()
                .find(|f| f.device == who.device && f.port == who.port)
                .is_some_and(|f| !f.as_addresses().is_empty())
        };
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end && !(seen(&system_heard, &theirs) && seen(&desktop_heard, &ours))
        {
            let step = Duration::from_millis(100);
            system_heard.extend(system.next(step));
            desktop_heard.extend(desktop.next(step));
        }
        assert!(!system.denied());
        assert!(
            seen(&system_heard, &theirs) && seen(&desktop_heard, &ours),
            "system heard {system_heard:?}; mdns-sd heard {desktop_heard:?}"
        );
    }
}
