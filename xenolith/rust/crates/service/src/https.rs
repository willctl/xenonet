//! The second listener is optional. Its identity comes from the socket,
//! never from a header supplied by an HTTP client.
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use serde_json::Value;
use std::{
    net::{SocketAddr, TcpListener},
    path::Path,
    sync::Arc,
};

#[derive(Clone)]
pub struct Https {
    pub authority: Arc<str>,
    pub config: Arc<ServerConfig>,
}

pub fn bind(config: &Value) -> Result<Option<(TcpListener, Https)>, String> {
    let c = &config["https"];
    if c.is_null() {
        return Ok(None);
    }
    let field = |key: &str| c[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("https.{key} is required"));
    let address: SocketAddr = field("listen")?.parse().map_err(|_| "https.listen needs an IP address and port")?;
    if address.port() == 0 || address.ip().is_multicast() || address.ip().is_unspecified() {
        return Err("Choose a specific interface address and a nonzero HTTPS port".into());
    }
    let name = field("host")?.to_ascii_lowercase();
    if !name.is_ascii() || name.ends_with('.') || name.contains('_') || rustls::pki_types::ServerName::try_from(name.as_str()).is_err() {
        return Err("https.host needs the certificate's DNS name or IP address".into());
    }
    let mut authority = if name.contains(':') { format!("[{name}]") } else { name };
    if address.port() != 443 {
        authority.push_str(&format!(":{}", address.port()))
    }
    let cert = Path::new(field("cert")?);
    let key = Path::new(field("key")?);
    if !cert.is_absolute() || !key.is_absolute() {
        return Err("Use absolute HTTPS certificate and key paths".into());
    }
    let certs = CertificateDer::pem_file_iter(cert).map_err(|_| "Cannot open HTTPS certificate chain")?.collect::<Result<Vec<_>, _>>().map_err(|_| "Invalid PEM certificate chain")?;
    let key = PrivateKeyDer::from_pem_file(key).map_err(|_| "Cannot read HTTPS private key as PEM")?;
    // Use the same provider as the network transport, without a second TLS stack.
    #[expect(deprecated, reason = "The workspace uses ring, which lacks post-quantum key exchange")]
    let provider = rustls::crypto::ring::default_provider();
    let mut tls = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|_| "TLS initialization failed")?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|_| "Invalid HTTPS certificate or mismatched key")?;
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    let listener = TcpListener::bind(address).map_err(|e| format!("cannot listen on {address}: {e}"))?;
    Ok(Some((listener, Https { authority: authority.into(), config: Arc::new(tls) })))
}
