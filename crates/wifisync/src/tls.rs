//! Mutual TLS 1.3 where a certificate is accepted by its fingerprint, never
//! by a chain of authorities.
//!
//! The client accepts the server's certificate only when its fingerprint is
//! the expected one (from the QR code, or the pin). The server accepts any
//! client certificate at the TLS level (the handshake still proves the
//! client holds that certificate's key) and the server code then checks the
//! fingerprint against its pins, or against a pairing proof.

use std::net::TcpStream;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, ConnectionCommon, DigitallySignedStruct,
    DistinguishedName, ServerConfig, ServerConnection, SideData, SignatureScheme, StreamOwned,
};

use crate::identity::{CERT_NAME, Fingerprint, Identity};
use crate::{Error, Result};

/// A connection, read and written like a socket.
pub(crate) trait Io: std::io::Read + std::io::Write + Send {}
impl<T: std::io::Read + std::io::Write + Send> Io for T {}

/// A finished TLS connection and the fingerprint of the peer's certificate.
pub(crate) struct Secured {
    pub io: Box<dyn Io>,
    pub peer: Fingerprint,
}

/// How long a socket read waits before the loops look at the stop flag.
const POLL: Duration = Duration::from_millis(200);

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn tls_error(e: &rustls::Error) -> Error {
    Error::Tls(e.to_string())
}

#[derive(Debug)]
struct PinnedServer {
    expected: Fingerprint,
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
        if Fingerprint::of_cert(end_entity.as_ref()) == self.expected {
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

#[derive(Debug)]
struct AnyClient {
    algorithms: WebPkiSupportedAlgorithms,
}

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

fn chain(identity: &Identity) -> Vec<CertificateDer<'static>> {
    vec![CertificateDer::from(identity.cert_der().to_vec())]
}

pub(crate) fn server_config(identity: &Identity) -> Result<Arc<ServerConfig>> {
    let provider = provider();
    let verifier = AnyClient {
        algorithms: provider.signature_verification_algorithms,
    };
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| tls_error(&e))?
        .with_client_cert_verifier(Arc::new(verifier))
        .with_single_cert(chain(identity), identity.key())
        .map_err(|e| tls_error(&e))?;
    Ok(Arc::new(config))
}

pub(crate) fn client_config(
    identity: &Identity,
    expected: Fingerprint,
) -> Result<Arc<ClientConfig>> {
    let provider = provider();
    let verifier = PinnedServer {
        expected,
        algorithms: provider.signature_verification_algorithms,
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| tls_error(&e))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(chain(identity), identity.key())
        .map_err(|e| tls_error(&e))?;
    Ok(Arc::new(config))
}

/// Runs the handshake to its end (within `limit`, or until `stopped`), then
/// returns the peer's fingerprint and switches the socket to short reads so
/// loops can check the stop flag.
fn finish<C, S>(
    mut stream: StreamOwned<C, TcpStream>,
    limit: Duration,
    stopped: &dyn Fn() -> bool,
) -> Result<Secured>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Send + 'static,
    S: SideData + 'static,
{
    fades_bep::handshake::complete(&mut stream.conn, &stream.sock, limit, stopped)?;
    let peer = stream
        .conn
        .peer_certificates()
        .and_then(<[CertificateDer<'_>]>::first)
        .map(|c| Fingerprint::of_cert(c.as_ref()))
        .ok_or_else(|| Error::Tls("the peer sent no certificate".into()))?;
    stream.sock.set_read_timeout(Some(POLL))?;
    Ok(Secured {
        io: Box::new(stream),
        peer,
    })
}

pub(crate) fn accept(
    identity: &Identity,
    tcp: TcpStream,
    handshake_timeout: Duration,
    stopped: &dyn Fn() -> bool,
) -> Result<Secured> {
    prepare(&tcp, handshake_timeout)?;
    let conn = ServerConnection::new(server_config(identity)?).map_err(|e| tls_error(&e))?;
    finish(StreamOwned::new(conn, tcp), handshake_timeout, stopped)
}

pub(crate) fn connect(
    identity: &Identity,
    expected: Fingerprint,
    tcp: TcpStream,
    handshake_timeout: Duration,
    stopped: &dyn Fn() -> bool,
) -> Result<Secured> {
    prepare(&tcp, handshake_timeout)?;
    let name = ServerName::try_from(CERT_NAME).map_err(|e| Error::Tls(e.to_string()))?;
    let conn = ClientConnection::new(client_config(identity, expected)?, name)
        .map_err(|e| tls_error(&e))?;
    finish(StreamOwned::new(conn, tcp), handshake_timeout, stopped)
}

fn prepare(tcp: &TcpStream, handshake_timeout: Duration) -> Result<()> {
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(handshake_timeout))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    Ok(())
}
