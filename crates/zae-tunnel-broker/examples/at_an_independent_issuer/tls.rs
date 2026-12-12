//! TLS on loopback, with a certificate for `127.0.0.1` from a certificate authority of the
//! test's own, `ca.pem`. A client that trusts that authority alone, as the command line
//! does with `SSL_CERT_FILE` set to it on Linux, finds the issuer and the broker at
//! `https` addresses, as the construct requires of an issuer's (spec #360, decision 43).
//!
//! The files were made with OpenSSL 3, each to last a hundred years:
//!
//! ```text
//! openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 36500 \
//!   -subj "/CN=zae-tunnel test authority" \
//!   -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign"
//! openssl req -newkey rsa:2048 -nodes -keyout leaf.key -out leaf.csr -subj "/CN=127.0.0.1"
//! openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 36500 \
//!   -extfile ext -out leaf.pem   # ext: CA:FALSE, serverAuth, IP:127.0.0.1, DNS:localhost
//! openssl x509 -in leaf.pem -outform der -out loopback.der
//! openssl pkcs8 -topk8 -nocrypt -in leaf.key -outform der -out loopback-key.der
//! openssl genrsa -out sign.pem 2048
//! openssl rsa -in sign.pem -traditional -outform der -out signing-key.der
//! ```
//!
//! The authority's key was not kept, so nothing else can be signed by it.

use std::{io, net::SocketAddr, sync::Arc};

use axum::serve::Listener;
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, pem::PemObject},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

const AUTHORITY: &[u8] = include_bytes!("ca.pem");
const CERTIFICATE: &[u8] = include_bytes!("loopback.der");
const KEY: &[u8] = include_bytes!("loopback-key.der");

/// The path of the authority's certificate, for a client to trust.
pub fn authority() -> String {
    let folder = env!("CARGO_MANIFEST_DIR");
    format!("{folder}/examples/at_an_independent_issuer/ca.pem")
}

/// An HTTP client that trusts the test's certificate authority alone.
pub fn client() -> reqwest::Client {
    let authority = reqwest::Certificate::from_pem(AUTHORITY).unwrap();
    reqwest::Client::builder()
        .tls_certs_only([authority])
        .build()
        .unwrap()
}

/// A listener on loopback that hands on each connection once its handshake is done, so
/// that a connection that never finishes one, as a browser's guess ahead may, holds
/// nobody up.
pub struct Tls {
    accepted: mpsc::UnboundedReceiver<(TlsStream<TcpStream>, SocketAddr)>,
    address: SocketAddr,
}

impl Tls {
    pub async fn bind() -> Tls {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let authority = CertificateDer::from_pem_slice(AUTHORITY).unwrap();
        let chain = vec![CertificateDer::from(CERTIFICATE.to_vec()), authority];
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY.to_vec()));
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let (accept, accepted) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                // An error of one accept, as a full table of files, ends no listener:
                // it is said, and the next is taken a moment later, as axum's own does.
                let (stream, from) = match listener.accept().await {
                    Ok(accepted) => accepted,
                    Err(error) => {
                        eprintln!("at_an_independent_issuer: accept: {error}");
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let (acceptor, accept) = (acceptor.clone(), accept.clone());
                tokio::spawn(async move {
                    if let Ok(stream) = acceptor.accept(stream).await {
                        let _ = accept.send((stream, from));
                    }
                });
            }
        });
        Tls { accepted, address }
    }

    /// Its `https` address.
    pub fn url(&self) -> String {
        format!("https://{}", self.address)
    }
}

impl Listener for Tls {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.accepted.recv().await {
            Some(accepted) => accepted,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.address)
    }
}
