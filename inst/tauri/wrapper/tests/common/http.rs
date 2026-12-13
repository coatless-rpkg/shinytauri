//! A scripted HTTP server on 127.0.0.1 for the download tests, the same server over TLS with the fixture certificate, and one that serves a folder's files, the real-R tests' package
//! repository. It uses only std and rustls, so no crate is
//! added.
//!
//! Each connection gets the next reply of the script, the last one
//! repeating, and is closed after it. reqwest would otherwise send its next
//! request (a redirect, or the download after the online check) on the same
//! connection, which this server never reads again.

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

/// The fixture's self-signed certificate for `127.0.0.1`, which no trust
/// store holds.
const CERT: &[u8] = include_bytes!("../fixtures/tls/cert.der");

/// The fixture certificate's key, PKCS #8.
const KEY: &[u8] = include_bytes!("../fixtures/tls/key.der");

/// How long a connection waits for the request head before it gives up.
const HEAD_WAIT: Duration = Duration::from_secs(10);

/// How often a held connection looks whether the server is gone.
const HOLD_POLL: Duration = Duration::from_millis(20);

/// One answer to one connection.
#[derive(Clone)]
pub enum Reply {
    /// These bytes, then the connection closes.
    Raw(Vec<u8>),
    /// No answer: the connection stays open until the server is dropped.
    Hold,
    /// The head and then the body, which may be shorter than the head
    /// announces, then the connection closes.
    Cut { head: Vec<u8>, body: Vec<u8> },
    /// The head and the start of the body, then nothing more: the
    /// connection stays open until the server is dropped, so the client
    /// waits inside the body rather than for the head.
    Stall { head: Vec<u8>, body: Vec<u8> },
    /// The head after `head_after`, then each part after its own wait, then
    /// the connection closes. A server dropped during a wait
    /// sends nothing more.
    Paced {
        head: Vec<u8>,
        head_after: Duration,
        parts: Vec<(Duration, Vec<u8>)>,
    },
    /// The file under this folder that a `GET` names, with 200, or 404 for
    /// any other request ([`serve_folder`]).
    Folder(PathBuf),
}

/// A running server. Dropping it closes held connections and stops it.
pub struct Server {
    pub port: u16,
    scheme: &'static str,
    shared: Arc<Shared>,
    acceptor: Option<JoinHandle<()>>,
}

/// What the server's threads share with the test.
struct Shared {
    replies: Vec<Reply>,
    tls: Option<Arc<ServerConfig>>,
    requests: Mutex<Vec<String>>,
    connections: AtomicUsize,
    stopped: AtomicBool,
}

impl Server {
    /// `http://127.0.0.1:<port><path>`, or `https` for [`serve_tls`].
    pub fn url(&self, path: &str) -> String {
        format!("{}://127.0.0.1:{}{path}", self.scheme, self.port)
    }

    /// The head of every request read so far, in the order they arrived.
    pub fn requests(&self) -> Vec<String> {
        self.shared
            .requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How many connections the server has accepted.
    pub fn connections(&self) -> usize {
        self.shared.connections.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        // Wakes the acceptor, which then sees the flag and ends.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(acceptor) = self.acceptor.take() {
            let _ = acceptor.join();
        }
    }
}

/// Serves `replies` over plain HTTP, one per connection, the last repeating.
pub fn serve(replies: Vec<Reply>) -> Server {
    start(replies, None, "http")
}

/// Serves the files under `root` over plain HTTP: a `GET`
/// of a file there gets 200 with its bytes, and anything else 404.
/// [`Server::requests`] holds each request's head, so its path too.
pub fn serve_folder(root: &Path) -> Server {
    serve(vec![Reply::Folder(root.to_path_buf())])
}

/// Serves `reply` to every connection over TLS with the fixture certificate.
pub fn serve_tls(reply: Reply) -> Server {
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY.to_vec()));
    // The provider the wrapper installs, which rustls 0.23.48
    // deprecates for having no post-quantum key exchange.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("the ring provider's protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(CERT.to_vec())], key)
        .expect("the fixture certificate and key");
    start(vec![reply], Some(Arc::new(config)), "https")
}

fn start(replies: Vec<Reply>, tls: Option<Arc<ServerConfig>>, scheme: &'static str) -> Server {
    assert!(!replies.is_empty(), "a server needs at least one reply");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
    let port = listener.local_addr().expect("the server's address").port();
    let shared = Arc::new(Shared {
        replies,
        tls,
        requests: Mutex::new(Vec::new()),
        connections: AtomicUsize::new(0),
        stopped: AtomicBool::new(false),
    });
    let acceptor = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || accept(&listener, &shared))
    };
    Server {
        port,
        scheme,
        shared,
        acceptor: Some(acceptor),
    }
}

/// Accepts connections until the server is dropped, answering each on its
/// own thread, so a held connection never blocks the next.
fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stopped.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let index = shared.connections.fetch_add(1, Ordering::SeqCst);
        let reply = shared.replies[index.min(shared.replies.len() - 1)].clone();
        let shared = Arc::clone(shared);
        thread::spawn(move || answer(stream, &reply, &shared));
    }
}

/// Answers one connection, then closes it.
fn answer(tcp: TcpStream, reply: &Reply, shared: &Shared) {
    let _ = tcp.set_read_timeout(Some(HEAD_WAIT));
    // Each write leaves at once, rather than waiting for the client to
    // acknowledge the one before (Nagle). A client that delays its
    // acknowledgement, as Windows does, would otherwise get a second small
    // write, such as `Stall`'s body after its head, only after its delay,
    // past a short stall limit; and the gaps between `Paced` parts would not
    // be the reply's own.
    let _ = tcp.set_nodelay(true);
    match &shared.tls {
        None => respond(&tcp, reply, shared),
        Some(config) => {
            // A client that refuses the certificate ends the handshake, so
            // the head is never read and nothing is recorded.
            if let Ok(conn) = ServerConnection::new(Arc::clone(config)) {
                respond(StreamOwned::new(conn, &tcp), reply, shared);
            }
        }
    }
    let _ = tcp.shutdown(Shutdown::Write);
}

/// Reads the request head, records it and sends `reply`.
fn respond(mut stream: impl Read + Write, reply: &Reply, shared: &Shared) {
    let Some(head) = read_head(&mut stream) else {
        return;
    };
    shared
        .requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(head.clone());
    match reply {
        Reply::Raw(bytes) => {
            let _ = stream.write_all(bytes);
        }
        Reply::Cut { head, body } => {
            let _ = stream.write_all(head);
            let _ = stream.write_all(body);
        }
        Reply::Hold => hold(shared),
        Reply::Stall { head, body } => {
            let _ = stream.write_all(head);
            let _ = stream.write_all(body);
            let _ = stream.flush();
            hold(shared);
        }
        Reply::Paced {
            head,
            head_after,
            parts,
        } => {
            let writes = std::iter::once((*head_after, head))
                .chain(parts.iter().map(|(wait, part)| (*wait, part)));
            for (wait, bytes) in writes {
                if !pause(shared, wait) || stream.write_all(bytes).is_err() {
                    break;
                }
                let _ = stream.flush();
            }
        }
        Reply::Folder(root) => {
            let _ = stream.write_all(&from_folder(root, &head));
        }
    }
    let _ = stream.flush();
}

/// The answer to the request `head` from the folder `root`: 200 with the
/// file that a `GET`'s path names under `root`, or 404 when the request is
/// no `GET`, a part of its path is `.` or `..` or holds anything but ASCII
/// letters, digits, `.`, `_` and `-`, or it names no file. So no request
/// reaches outside `root`.
fn from_folder(root: &Path, head: &str) -> Vec<u8> {
    let mut words = head.split_whitespace();
    let (Some("GET"), Some(target)) = (words.next(), words.next()) else {
        return status_bytes(404);
    };
    let path = target.split('?').next().unwrap_or_default();
    let mut file = root.to_path_buf();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        let plain = part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !plain || part == "." || part == ".." {
            return status_bytes(404);
        }
        file.push(part);
    }
    match std::fs::read(&file) {
        Ok(body) if file.is_file() => ok_bytes(&body),
        _ => status_bytes(404),
    }
}

/// Waits until the server is dropped.
fn hold(shared: &Shared) {
    while !shared.stopped.load(Ordering::SeqCst) {
        thread::sleep(HOLD_POLL);
    }
}

/// Waits `wait`, or until the server is dropped if that comes first; gives
/// whether the server still runs.
fn pause(shared: &Shared, wait: Duration) -> bool {
    let end = Instant::now() + wait;
    loop {
        if shared.stopped.load(Ordering::SeqCst) {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        thread::sleep(left.min(HOLD_POLL));
    }
}

/// The request up to and including its blank line, or `None` if the client
/// closed or failed first.
fn read_head(stream: &mut impl Read) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    // One byte at a time, so nothing after the head is read: unread bytes
    // left in the socket would make the close a reset, which can throw away
    // a reply the client has not read yet.
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) => return None,
            Ok(_) => head.push(byte[0]),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

/// `200 OK` with `body` and its `Content-Length`.
pub fn ok(body: &[u8]) -> Reply {
    Reply::Raw(ok_bytes(body))
}

/// The bytes of [`ok`].
fn ok_bytes(body: &[u8]) -> Vec<u8> {
    let mut bytes = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// `200 OK` with the body in chunks and no `Content-Length`.
pub fn chunked(parts: &[&[u8]]) -> Reply {
    let mut bytes =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
    for part in parts {
        bytes.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
        bytes.extend_from_slice(part);
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(b"0\r\n\r\n");
    Reply::Raw(bytes)
}

/// The status `code` with an empty body.
pub fn status(code: u16) -> Reply {
    Reply::Raw(status_bytes(code))
}

/// The bytes of [`status`].
fn status_bytes(code: u16) -> Vec<u8> {
    format!("HTTP/1.1 {code} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
}

/// `302 Found` to `location`, with an empty body.
pub fn redirect(location: &str) -> Reply {
    Reply::Raw(
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes(),
    )
}
