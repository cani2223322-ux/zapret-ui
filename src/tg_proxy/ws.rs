//! Асинхронный клиент WebSocket поверх TCP/TLS (RFC 6455) с поддержкой
//! Domain Fronting и строгой проверки сертификата на целевой домен.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand_core::{OsRng, RngCore};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

const OP_CONT: u8 = 0x0;
const OP_TEXT: u8 = 0x1;
const OP_BINARY: u8 = 0x2;
const OP_CLOSE: u8 = 0x8;
const OP_PING: u8 = 0x9;
const OP_PONG: u8 = 0xA;

const MAX_MESSAGE_LEN: usize = 16 * 1024 * 1024;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct WsHandshakeError {
    pub status_code: u16,
    pub status_line: String,
}

impl std::fmt::Display for WsHandshakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HTTP {}: {}", self.status_code, self.status_line)
    }
}

impl std::error::Error for WsHandshakeError {}

/// Проверяет сертификат против реального домена (`expected_name`),
/// даже когда TLS SNI подменён для Domain Fronting.
#[derive(Debug)]
struct FrontingCertVerifier {
    inner: Arc<WebPkiServerVerifier>,
    expected_name: ServerName<'static>,
    fallback_name: Option<ServerName<'static>>,
}

impl ServerCertVerifier for FrontingCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(
            end_entity,
            intermediates,
            &self.expected_name,
            ocsp_response,
            now,
        ) {
            Ok(v) => Ok(v),
            Err(
                err @ rustls::Error::InvalidCertificate(
                    rustls::CertificateError::NotValidForName
                        | rustls::CertificateError::NotValidForNameContext { .. },
                ),
            ) => {
                if let Some(ref fb) = self.fallback_name {
                    self.inner
                        .verify_server_cert(end_entity, intermediates, fb, ocsp_response, now)
                } else {
                    Err(err)
                }
            }
            Err(err) => Err(err),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn root_cert_store() -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    Arc::clone(ROOTS.get_or_init(|| {
        let mut store = RootCertStore::empty();
        store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(store)
    }))
}

fn standard_tls_config() -> Arc<ClientConfig> {
    static CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    Arc::clone(CFG.get_or_init(|| {
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("valid rustls protocol versions")
            .with_root_certificates((*root_cert_store()).clone())
            .with_no_client_auth();
        Arc::new(cfg)
    }))
}

fn fronting_tls_config(expected_domain: &str) -> Result<Arc<ClientConfig>, String> {
    let expected_name = ServerName::try_from(expected_domain.to_string())
        .map_err(|_| format!("Недопустимое имя хоста TLS: {expected_domain}"))?
        .to_owned();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let inner = WebPkiServerVerifier::builder_with_provider(root_cert_store(), Arc::clone(&provider))
        .build()
        .map_err(|e| format!("Ошибка инициализации WebPkiServerVerifier: {e}"))?;
    let fallback_name = if expected_domain.to_ascii_lowercase().ends_with(".telegram.org") {
        ServerName::try_from("web.telegram.org".to_string())
            .ok()
            .map(|n| n.to_owned())
    } else {
        None
    };
    let verifier = Arc::new(FrontingCertVerifier {
        inner,
        expected_name,
        fallback_name,
    });
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("Ошибка версий TLS: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

pub enum WsStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl WsStream {
    fn tcp_ref(&self) -> &TcpStream {
        match self {
            WsStream::Plain(s) => s,
            WsStream::Tls(s) => s.get_ref().0,
        }
    }
}

impl AsyncRead for WsStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            WsStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            WsStream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for WsStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            WsStream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            WsStream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            WsStream::Plain(s) => Pin::new(s).poll_flush(cx),
            WsStream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            WsStream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            WsStream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

#[derive(Debug)]
pub enum WsConnectError {
    Timeout,
    Handshake(WsHandshakeError),
    Other(String),
}

impl std::fmt::Display for WsConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WsConnectError::Timeout => write!(f, "таймаут соединения"),
            WsConnectError::Handshake(e) => write!(f, "{e}"),
            WsConnectError::Other(s) => write!(f, "{s}"),
        }
    }
}

pub struct RawWebSocket {
    stream: WsStream,
}

pub struct WsReader {
    reader: ReadHalf<WsStream>,
    frag: Vec<u8>,
    closed: bool,
}

pub struct WsWriter {
    writer: WriteHalf<WsStream>,
    closed: bool,
}

impl RawWebSocket {
    pub async fn connect(
        connect_host: &str,
        http_host: &str,
        path: &str,
        sni_override: Option<&str>,
        secure: bool,
        timeout: Duration,
    ) -> Result<Self, WsConnectError> {
        Self::connect_with_protocol(
            connect_host,
            http_host,
            path,
            sni_override,
            secure,
            Some("binary"),
            timeout,
        )
        .await
    }

    pub async fn connect_with_protocol(
        connect_host: &str,
        http_host: &str,
        path: &str,
        sni_override: Option<&str>,
        secure: bool,
        subprotocol: Option<&str>,
        timeout: Duration,
    ) -> Result<Self, WsConnectError> {
        let port = if secure { 443 } else { 80 };
        let res = tokio::time::timeout(timeout, async {
            let tcp = TcpStream::connect((connect_host, port))
                .await
                .map_err(|e| WsConnectError::Other(format!("TCP {connect_host}:{port}: {e}")))?;
            let _ = tcp.set_nodelay(true);

            let mut stream = if secure {
                let sni_host = sni_override.unwrap_or(http_host);
                let cfg = if sni_override.is_some() {
                    fronting_tls_config(http_host).map_err(WsConnectError::Other)?
                } else {
                    standard_tls_config()
                };
                let server_name = ServerName::try_from(sni_host.to_string())
                    .map_err(|_| WsConnectError::Other(format!("Некорректный SNI: {sni_host}")))?;
                let tls = TlsConnector::from(cfg)
                    .connect(server_name, tcp)
                    .await
                    .map_err(|e| WsConnectError::Other(format!("TLS {sni_host}: {e}")))?;
                WsStream::Tls(Box::new(tls))
            } else {
                WsStream::Plain(tcp)
            };

            let mut key_raw = [0u8; 16];
            OsRng.fill_bytes(&mut key_raw);
            let ws_key = B64.encode(key_raw);

            let proto_header = match subprotocol {
                Some(proto) => format!("Sec-WebSocket-Protocol: {proto}\r\n"),
                None => String::new(),
            };
            let req = format!(
                "GET {path} HTTP/1.1\r\n\
                 Host: {http_host}\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Key: {ws_key}\r\n\
                 Sec-WebSocket-Version: 13\r\n\
                 {proto_header}\
                 \r\n"
            );
            stream
                .write_all(req.as_bytes())
                .await
                .map_err(|e| WsConnectError::Other(format!("WS request write: {e}")))?;
            stream
                .flush()
                .await
                .map_err(|e| WsConnectError::Other(format!("WS request flush: {e}")))?;

            let mut resp_bytes = Vec::with_capacity(512);
            let mut single = [0u8; 1];
            let mut found_end = false;
            while resp_bytes.len() < 8192 {
                let n = stream
                    .read(&mut single)
                    .await
                    .map_err(|e| WsConnectError::Other(format!("WS response read: {e}")))?;
                if n == 0 {
                    return Err(WsConnectError::Handshake(WsHandshakeError {
                        status_code: 0,
                        status_line: "пустой ответ".to_string(),
                    }));
                }
                resp_bytes.push(single[0]);
                if resp_bytes.ends_with(b"\r\n\r\n") || resp_bytes.ends_with(b"\n\n") {
                    found_end = true;
                    break;
                }
            }
            if !found_end {
                return Err(WsConnectError::Handshake(WsHandshakeError {
                    status_code: 0,
                    status_line: "слишком длинные HTTP-заголовки ответа".to_string(),
                }));
            }

            let resp_text = String::from_utf8_lossy(&resp_bytes);
            let first_line = resp_text.lines().next().unwrap_or("").trim().to_string();
            let status_code = first_line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            if status_code != 101 {
                return Err(WsConnectError::Handshake(WsHandshakeError {
                    status_code,
                    status_line: first_line,
                }));
            }

            Ok(Self { stream })
        })
        .await;

        match res {
            Ok(inner) => inner,
            Err(_) => Err(WsConnectError::Timeout),
        }
    }

    pub async fn is_alive(&self) -> bool {
        let tcp = self.stream.tcp_ref();
        let mut probe = [0u8; 1];
        tokio::select! {
            biased;
            res = tcp.peek(&mut probe) => match res {
                Ok(0) | Err(_) => false,
                Ok(_) => true, // напр. TLS 1.3 NewSessionTicket в буфере; соединение живо
            },
            _ = std::future::ready(()) => true,
        }
    }

    pub async fn send_init(&mut self, data: &[u8]) -> Result<(), String> {
        let frame = build_ws_frame(OP_BINARY, data, true);
        tokio::time::timeout(Duration::from_secs(10), async {
            self.stream
                .write_all(&frame)
                .await
                .map_err(|e| format!("WS init write: {e}"))?;
            self.stream
                .flush()
                .await
                .map_err(|e| format!("WS init flush: {e}"))
        })
        .await
        .map_err(|_| "WS init таймаут".to_string())?
    }

    pub fn into_split(self) -> (WsReader, WsWriter) {
        let (r, w) = tokio::io::split(self.stream);
        (
            WsReader {
                reader: r,
                frag: Vec::new(),
                closed: false,
            },
            WsWriter {
                writer: w,
                closed: false,
            },
        )
    }

    pub async fn close(mut self) {
        let frame = build_ws_frame(OP_CLOSE, &[], true);
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
            let _ = self.stream.write_all(&frame).await;
            let _ = self.stream.shutdown().await;
        })
        .await;
    }
}

pub enum WsReadEvent {
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Close(Vec<u8>),
}

impl WsReader {
    pub async fn recv_event(&mut self) -> Result<Option<WsReadEvent>, String> {
        while !self.closed {
            let (opcode, payload, fin) = read_ws_frame(&mut self.reader).await?;
            match opcode {
                OP_CLOSE => {
                    self.closed = true;
                    let code_bytes = if payload.len() >= 2 {
                        payload[..2].to_vec()
                    } else {
                        Vec::new()
                    };
                    return Ok(Some(WsReadEvent::Close(code_bytes)));
                }
                OP_PING => {
                    return Ok(Some(WsReadEvent::Ping(payload)));
                }
                OP_PONG => continue,
                OP_CONT | OP_TEXT | OP_BINARY => {
                    if fin && self.frag.is_empty() {
                        return Ok(Some(WsReadEvent::Binary(payload)));
                    }
                    self.frag.extend_from_slice(&payload);
                    if self.frag.len() > MAX_MESSAGE_LEN {
                        return Err(format!(
                            "Слишком большое сообщение WS: {} байт",
                            self.frag.len()
                        ));
                    }
                    if fin {
                        let msg = std::mem::take(&mut self.frag);
                        return Ok(Some(WsReadEvent::Binary(msg)));
                    }
                }
                _ => continue,
            }
        }
        Ok(None)
    }
}

impl WsWriter {
    pub async fn send_binary(&mut self, data: &[u8]) -> Result<(), String> {
        if self.closed {
            return Err("WebSocket закрыт".to_string());
        }
        let frame = build_ws_frame(OP_BINARY, data, true);
        self.writer
            .write_all(&frame)
            .await
            .map_err(|e| format!("WS write: {e}"))?;
        self.writer
            .flush()
            .await
            .map_err(|e| format!("WS flush: {e}"))
    }

    pub async fn send_batch(&mut self, parts: &[Vec<u8>]) -> Result<(), String> {
        if self.closed {
            return Err("WebSocket закрыт".to_string());
        }
        for part in parts {
            let frame = build_ws_frame(OP_BINARY, part, true);
            self.writer
                .write_all(&frame)
                .await
                .map_err(|e| format!("WS batch write: {e}"))?;
        }
        self.writer
            .flush()
            .await
            .map_err(|e| format!("WS batch flush: {e}"))
    }

    pub async fn send_pong(&mut self, payload: &[u8]) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let frame = build_ws_frame(OP_PONG, payload, true);
        self.writer
            .write_all(&frame)
            .await
            .map_err(|e| format!("WS pong write: {e}"))?;
        self.writer
            .flush()
            .await
            .map_err(|e| format!("WS pong flush: {e}"))
    }

    pub async fn close_gracefully(&mut self, code_payload: &[u8]) {
        if !self.closed {
            self.closed = true;
            let frame = build_ws_frame(OP_CLOSE, code_payload, true);
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
                let _ = self.writer.write_all(&frame).await;
                let _ = self.writer.shutdown().await;
            })
            .await;
        }
    }
}

fn xor_mask_in_place(data: &mut [u8], mask: [u8; 4]) {
    for (i, b) in data.iter_mut().enumerate() {
        *b ^= mask[i & 3];
    }
}

pub fn build_ws_frame(opcode: u8, data: &[u8], mask: bool) -> Vec<u8> {
    let len = data.len();
    let fb = 0x80 | opcode;
    let mut out = Vec::with_capacity(14 + len);
    out.push(fb);
    let mask_bit = if mask { 0x80u8 } else { 0u8 };
    if len < 126 {
        out.push(mask_bit | (len as u8));
    } else if len < 65536 {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }

    if mask {
        let mut mask_key = [0u8; 4];
        OsRng.fill_bytes(&mut mask_key);
        out.extend_from_slice(&mask_key);
        let start = out.len();
        out.extend_from_slice(data);
        xor_mask_in_place(&mut out[start..], mask_key);
    } else {
        out.extend_from_slice(data);
    }
    out
}

async fn read_ws_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<(u8, Vec<u8>, bool), String> {
    let mut hdr = [0u8; 2];
    reader
        .read_exact(&mut hdr)
        .await
        .map_err(|e| format!("WS read header: {e}"))?;
    let fin = (hdr[0] & 0x80) != 0;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        reader
            .read_exact(&mut ext)
            .await
            .map_err(|e| format!("WS read len16: {e}"))?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader
            .read_exact(&mut ext)
            .await
            .map_err(|e| format!("WS read len64: {e}"))?;
        let raw = u64::from_be_bytes(ext);
        if raw > MAX_MESSAGE_LEN as u64 {
            return Err(format!("Слишком большой фрейм WS: {raw} байт"));
        }
        len = raw as usize;
    }
    if len > MAX_MESSAGE_LEN {
        return Err(format!("Слишком большой фрейм WS: {len} байт"));
    }
    let mask_key = if masked {
        let mut m = [0u8; 4];
        reader
            .read_exact(&mut m)
            .await
            .map_err(|e| format!("WS read mask: {e}"))?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; len];
    if len > 0 {
        reader
            .read_exact(&mut payload)
            .await
            .map_err(|e| format!("WS read payload: {e}"))?;
    }
    if let Some(m) = mask_key {
        xor_mask_in_place(&mut payload, m);
    }
    Ok((opcode, payload, fin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[tokio::test]
    async fn websocket_frame_encode_decode_roundtrip() {
        for size in [0usize, 12, 126, 2048, 70_000] {
            let payload: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let frame = build_ws_frame(OP_BINARY, &payload, true);
            let mut cursor = Cursor::new(frame);
            let (op, decoded, fin) = read_ws_frame(&mut cursor).await.unwrap();
            assert_eq!(op, OP_BINARY);
            assert!(fin);
            assert_eq!(decoded, payload);
        }
    }

    #[tokio::test]
    async fn raw_websocket_is_alive_detects_peer_close() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accept_task = tokio::spawn(async move { listener.accept().await.unwrap().0 });
        let client = TcpStream::connect(addr).await.unwrap();
        let server = accept_task.await.unwrap();

        let ws = RawWebSocket {
            stream: WsStream::Plain(client),
        };
        assert!(ws.is_alive().await);

        drop(server);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!ws.is_alive().await);
    }
}
