//! Mutual TLS 1.3 where the peer's certificate is accepted by its hash (the
//! device ID), never by a chain of authorities, and the protocol name
//! `bep/1.0` must be agreed (ALPN).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName,
    RootCertStore, ServerConfig, ServerConnection, SignatureScheme, StreamOwned,
};

use crate::device_id::DeviceId;
use crate::handshake;
use crate::identity::Identity;
use crate::{Error, Result};

pub const ALPN: &[u8] = b"bep/1.0";

/// How long a socket read waits before the loops look at the stop flag.
pub(crate) const POLL: Duration = Duration::from_millis(100);

/// A connection, read and written like a socket.
pub(crate) trait Io: Read + Write + Send {}
impl<T: Read + Write + Send> Io for T {}

pub(crate) fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Debug)]
struct PinnedServer {
    expected: DeviceId,
    seen: Arc<Mutex<Option<DeviceId>>>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let found = DeviceId::from_cert_der(end_entity.as_ref());
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(found);
        }
        if found == self.expected {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

fn client_config(
    identity: &Identity,
    expected: DeviceId,
    seen: Arc<Mutex<Option<DeviceId>>>,
) -> Result<Arc<ClientConfig>> {
    let provider = provider();
    let verifier = PinnedServer {
        expected,
        seen,
        algorithms: provider.signature_verification_algorithms,
    };
    let chain = vec![CertificateDer::from(identity.cert_der().to_vec())];
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| Error::Tls(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(chain, identity.key())
        .map_err(|e| Error::Tls(e.to_string()))?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    Ok(Arc::new(config))
}

fn explain(e: std::io::Error, expected: DeviceId, seen: &Mutex<Option<DeviceId>>) -> Error {
    let found = seen.lock().ok().and_then(|s| *s);
    let tls = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>());
    match (tls, found) {
        (Some(rustls::Error::InvalidCertificate(_)), Some(found)) if found != expected => {
            Error::WrongDevice { expected, found }
        }
        (Some(other), _) => Error::Tls(other.to_string()),
        (None, _) => io_error(e),
    }
}

/// Runs the handshake against the device that must have `expected` as its
/// ID. The returned stream reads with short timeouts so loops can look at
/// the stop flag.
pub(crate) fn connect(
    identity: &Identity,
    expected: DeviceId,
    tcp: TcpStream,
    handshake_timeout: Duration,
) -> Result<Box<dyn Io>> {
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(handshake_timeout))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    let seen = Arc::new(Mutex::new(None));
    let name = ServerName::try_from("fades").map_err(|e| Error::Tls(e.to_string()))?;
    let conn = ClientConnection::new(client_config(identity, expected, seen.clone())?, name)
        .map_err(|e| Error::Tls(e.to_string()))?;
    let mut stream = StreamOwned::new(conn, tcp);
    handshake::complete(&mut stream.conn, &stream.sock, handshake_timeout, &|| false)
        .map_err(|e| explain(e, expected, &seen))?;
    if stream.conn.alpn_protocol() != Some(ALPN) {
        return Err(Error::Tls(
            "the other side did not agree to the protocol name bep/1.0".into(),
        ));
    }
    stream.sock.set_read_timeout(Some(POLL))?;
    Ok(Box::new(stream))
}

/// Accepts any client certificate: the caller decides from the device ID
/// whether it knows the device. The signature is still checked, so the
/// client really holds the key of the certificate.
#[derive(Debug)]
struct AnyClient(WebPkiSupportedAlgorithms);

impl ClientCertVerifier for AnyClient {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// Accepts any server certificate (the relay protocol connection, where the
/// real check is the end-to-end handshake that follows).
#[derive(Debug)]
struct AnyServer(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for AnyServer {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// How a server's certificate is judged on the non-BEP connections.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Trust {
    /// The certificate must hash to this device ID.
    Pin(DeviceId),
    /// Any certificate (the connection is only a carrier).
    AnyCert,
    /// The usual chain check against the bundled public roots.
    WebPki,
}

/// A client TLS stream for the discovery and relay connections: TLS 1.2 or
/// 1.3, our certificate offered when `identity` is given.
pub(crate) fn client_stream(
    tcp: TcpStream,
    host: &str,
    trust: Trust,
    identity: Option<&Identity>,
    alpn: &[&[u8]],
    timeout: Duration,
) -> Result<StreamOwned<ClientConnection, TcpStream>> {
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let provider = provider();
    let algorithms = provider.signature_verification_algorithms;
    let seen = Arc::new(Mutex::new(None));
    let builder = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|e| Error::Tls(e.to_string()))?;
    let wants = match trust {
        Trust::WebPki => {
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            builder.with_root_certificates(roots)
        }
        Trust::Pin(expected) => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedServer {
                expected,
                seen: seen.clone(),
                algorithms,
            })),
        Trust::AnyCert => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyServer(algorithms))),
    };
    let mut config = match identity {
        Some(identity) => wants
            .with_client_auth_cert(
                vec![CertificateDer::from(identity.cert_der().to_vec())],
                identity.key(),
            )
            .map_err(|e| Error::Tls(e.to_string()))?,
        None => wants.with_no_client_auth(),
    };
    config.alpn_protocols = alpn.iter().map(|a| a.to_vec()).collect();
    let name = match trust {
        Trust::WebPki => ServerName::try_from(host.to_string()),
        _ => ServerName::try_from("fades".to_string()),
    }
    .map_err(|e| Error::Tls(e.to_string()))?;
    let conn =
        ClientConnection::new(Arc::new(config), name).map_err(|e| Error::Tls(e.to_string()))?;
    let mut stream = StreamOwned::new(conn, tcp);
    let expected = match trust {
        Trust::Pin(id) => id,
        _ => DeviceId::from_bytes([0; 32]),
    };
    handshake::complete(&mut stream.conn, &stream.sock, timeout, &|| false)
        .map_err(|e| explain(e, expected, &seen))?;
    Ok(stream)
}

/// A handshake past its limit is a timeout of ours, not a broken socket.
fn io_error(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::TimedOut {
        Error::Timeout(e.to_string())
    } else {
        Error::Io(e)
    }
}

fn server_error(e: std::io::Error) -> Error {
    let text = e
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .map(ToString::to_string);
    text.map_or_else(|| io_error(e), Error::Tls)
}

/// Runs the server side of the handshake. The client must present a
/// certificate; its device ID comes back with the stream. With a non-empty
/// `alpn` list the client must agree to one of the names.
pub(crate) fn accept_with(
    identity: &Identity,
    tcp: TcpStream,
    handshake_timeout: Duration,
    alpn: &[&[u8]],
    stopped: &dyn Fn() -> bool,
) -> Result<(StreamOwned<ServerConnection, TcpStream>, DeviceId)> {
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(handshake_timeout))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut stream = StreamOwned::new(server_connection(identity, alpn)?, tcp);
    handshake::complete(&mut stream.conn, &stream.sock, handshake_timeout, stopped)
        .map_err(server_error)?;
    if !alpn.is_empty()
        && stream
            .conn
            .alpn_protocol()
            .is_none_or(|p| !alpn.contains(&p))
    {
        return Err(Error::Tls(
            "the other side did not agree to the protocol name".into(),
        ));
    }
    let id = stream
        .conn
        .peer_certificates()
        .and_then(|certs| certs.first())
        .map(|cert| DeviceId::from_cert_der(cert.as_ref()))
        .ok_or_else(|| Error::Tls("the other side showed no certificate".into()))?;
    Ok((stream, id))
}

/// The server side of a connection: our certificate, any client's, TLS 1.3.
pub(crate) fn server_connection(identity: &Identity, alpn: &[&[u8]]) -> Result<ServerConnection> {
    let provider = provider();
    let verifier = AnyClient(provider.signature_verification_algorithms);
    let chain = vec![CertificateDer::from(identity.cert_der().to_vec())];
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| Error::Tls(e.to_string()))?
        .with_client_cert_verifier(Arc::new(verifier))
        .with_single_cert(chain, identity.key())
        .map_err(|e| Error::Tls(e.to_string()))?;
    config.alpn_protocols = alpn.iter().map(|a| a.to_vec()).collect();
    ServerConnection::new(Arc::new(config)).map_err(|e| Error::Tls(e.to_string()))
}

/// The BEP server side: ALPN `bep/1.0` required, reads with short timeouts
/// afterwards. Returns the stream and the device ID the client proved.
pub(crate) fn accept(
    identity: &Identity,
    tcp: TcpStream,
    handshake_timeout: Duration,
    stopped: &dyn Fn() -> bool,
) -> Result<(Box<dyn Io>, DeviceId)> {
    let (stream, id) = accept_with(identity, tcp, handshake_timeout, &[ALPN], stopped)?;
    stream.sock.set_read_timeout(Some(POLL))?;
    Ok((Box::new(stream), id))
}
