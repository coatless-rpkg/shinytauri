//! The static HTTP server for a shinylive site.
//!
//! It binds `127.0.0.1` on a port the OS picks and answers GET and HEAD
//! only. Every answer carries the headers that make the site's pages
//! cross-origin isolated, and `Cache-Control: no-cache`. Files go out whole,
//! as stored: no Range and no compression, so `.gz` files are plain bytes.

use std::convert::Infallible;
use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{ALLOW, CONTENT_LENGTH, CONTENT_TYPE, HeaderName, HeaderValue, LOCATION};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::debug::{self, Level};

/// The headers every answer carries, the errors and redirects too.
const HEADERS_ON_EVERY_ANSWER: [(&str, &str); 4] = [
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-embedder-policy", "require-corp"),
    ("cross-origin-resource-policy", "cross-origin"),
    ("cache-control", "no-cache"),
];

/// How long the server waits after a failed accept before it accepts again.
/// A full file table fails every accept at once, which would otherwise spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Characters a decoded path segment may not hold. `\` and `/` would split
/// the segment into more path parts after its checks, and `:` names a drive
/// or a stream on Windows.
const FORBIDDEN_IN_SEGMENT: [char; 4] = ['\0', '\\', '/', ':'];

/// The `Content-Type` of a served file, by its extension, case ignored.
pub fn mime_for(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" | "md" | "r" | "py" | "ts" | "pem" | "conf" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// What a request path names under the site's root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// A file to send, as `root` joined with the decoded path.
    File(PathBuf),
    /// A folder asked for without its trailing slash: the path to send the
    /// browser to instead.
    Redirect(String),
    NotFound,
    /// A path that leaves the root or that no file name may hold.
    Forbidden,
}

/// Finds what `path_and_query`, as the request sent it, names under `root`.
///
/// The path is percent-decoded segment by segment, and empty and `.`
/// segments are skipped. A `..` segment, a segment holding a NUL, `\`, `/`
/// or `:`, and anything whose real path is outside the root's real path are
/// [`Resolved::Forbidden`]. A folder gives its `index.html` when the path
/// ends in `/`, and a redirect to the path with that slash otherwise.
pub fn resolve(root: &Path, path_and_query: &str) -> Resolved {
    let (raw_path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_and_query, None),
    };
    let mut path = root.to_path_buf();
    for segment in raw_path.split('/') {
        // No name in the site can be bytes that are not UTF-8.
        let Ok(segment) = percent_decode_str(segment).decode_utf8() else {
            return Resolved::NotFound;
        };
        match segment.as_ref() {
            "" | "." => {}
            ".." => return Resolved::Forbidden,
            name if name.contains(FORBIDDEN_IN_SEGMENT) => return Resolved::Forbidden,
            name => path.push(name),
        }
    }
    let Ok(real_root) = root.canonicalize() else {
        return Resolved::NotFound;
    };
    match place(&real_root, &path) {
        Place::Folder if !raw_path.ends_with('/') => {
            return Resolved::Redirect(slashed(raw_path, query));
        }
        Place::Folder => path.push("index.html"),
        Place::File => return Resolved::File(path),
        Place::Outside => return Resolved::Forbidden,
        Place::Missing => return Resolved::NotFound,
    }
    match place(&real_root, &path) {
        Place::File => Resolved::File(path),
        Place::Outside => Resolved::Forbidden,
        Place::Folder | Place::Missing => Resolved::NotFound,
    }
}

/// What a path is, judged by where it really leads.
enum Place {
    File,
    Folder,
    /// It leads out of the root, through a link.
    Outside,
    /// Nothing is there, or nothing that can be served.
    Missing,
}

fn place(real_root: &Path, path: &Path) -> Place {
    let Ok(real) = path.canonicalize() else {
        return Place::Missing;
    };
    if !real.starts_with(real_root) {
        return Place::Outside;
    }
    match fs::metadata(&real) {
        Ok(meta) if meta.is_dir() => Place::Folder,
        Ok(meta) if meta.is_file() => Place::File,
        _ => Place::Missing,
    }
}

/// The raw path with one leading slash and a trailing one, then the query.
/// A path that starts `//` must not stay that way: a browser would read
/// `//sub/` as a link to the host `sub`.
fn slashed(raw_path: &str, query: Option<&str>) -> String {
    let mut target = format!("/{}", raw_path.trim_start_matches('/'));
    if !target.ends_with('/') {
        target.push('/');
    }
    if let Some(query) = query {
        target.push('?');
        target.push_str(query);
    }
    target
}

/// A running server. Dropping it also stops the server, without waiting.
pub struct StaticServer {
    pub port: u16,
    close: oneshot::Sender<()>,
    accepting: JoinHandle<()>,
}

impl StaticServer {
    /// Stops accepting connections and frees the port. Connections already
    /// open are served until the browser closes them, as in shinyelectron.
    pub async fn close(self) {
        let _ = self.close.send(());
        let _ = self.accepting.await;
    }
}

/// Whether [`serve_dir`] needs an `index.html` at the site's root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootIndex {
    /// A single app's site, whose page is the root's `index.html`.
    Required,
    /// A suite's `shinylive-site`, whose root holds a folder per app,
    /// `shinylive/` and `shinylive-sw.js`, and no `index.html`, so `/`
    /// answers 404.
    NotRequired,
}

/// Serves the folder `root` on `127.0.0.1`, on a port the OS picks. With
/// [`RootIndex::Required`], a folder without `index.html` is refused.
pub async fn serve_dir(root: &Path, root_index: RootIndex) -> io::Result<StaticServer> {
    if root_index == RootIndex::Required && !root.join("index.html").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Could not find index.html in {}", root.display()),
        ));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let (close, closed) = oneshot::channel();
    let accepting = tokio::spawn(accept(listener, Arc::from(root), closed));
    Ok(StaticServer {
        port,
        close,
        accepting,
    })
}

/// Accepts connections until `closed` fires or its sender is dropped, and
/// serves each one in its own task.
async fn accept(listener: TcpListener, root: Arc<Path>, mut closed: oneshot::Receiver<()>) {
    loop {
        let accepted = tokio::select! {
            _ = &mut closed => return,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, _)) => {
                tokio::spawn(serve_connection(stream, Arc::clone(&root)));
            }
            Err(err) => {
                debug::log(
                    Level::Warn,
                    &format!("The app's server could not accept a connection: {err}"),
                );
                tokio::time::sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}

async fn serve_connection(stream: TcpStream, root: Arc<Path>) {
    let service = service_fn(move |request| {
        let root = Arc::clone(&root);
        async move { Ok::<_, Infallible>(answer(&root, &request).await) }
    });
    if let Err(err) = http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .await
    {
        debug::debug(&format!("A connection to the app's server ended: {err}"));
    }
}

async fn answer(root: &Path, request: &Request<Incoming>) -> Response<Full<Bytes>> {
    let method = request.method();
    let target = request.uri().path_and_query().map_or("/", |p| p.as_str());
    let response = match *method {
        Method::GET | Method::HEAD => match resolve(root, target) {
            Resolved::File(path) => file(&path, *method == Method::HEAD).await,
            Resolved::Redirect(location) => redirect(&location),
            Resolved::NotFound => empty(StatusCode::NOT_FOUND),
            Resolved::Forbidden => empty(StatusCode::FORBIDDEN),
        },
        _ => {
            let mut response = empty(StatusCode::METHOD_NOT_ALLOWED);
            response
                .headers_mut()
                .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
            response
        }
    };
    if response.status() != StatusCode::OK {
        debug::debug(&format!(
            "The app's server answered {} to {method} {target}",
            response.status().as_u16()
        ));
    }
    response
}

/// The file at `path`, or only its headers for a HEAD request.
async fn file(path: &Path, head_only: bool) -> Response<Full<Bytes>> {
    let content = if head_only {
        tokio::fs::metadata(path)
            .await
            .map(|meta| (Bytes::new(), meta.len()))
    } else {
        tokio::fs::read(path).await.map(|bytes| {
            let length = bytes.len() as u64;
            (Bytes::from(bytes), length)
        })
    };
    match content {
        Ok((body, length)) => {
            let mut response = with_headers(StatusCode::OK, body, length);
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static(mime_for(path)));
            response
        }
        Err(err) => {
            debug::debug(&format!("Could not read {}: {err}", path.display()));
            empty(StatusCode::NOT_FOUND)
        }
    }
}

fn redirect(location: &str) -> Response<Full<Bytes>> {
    // hyper accepts only paths that are valid header values, so this holds.
    let Ok(location) = HeaderValue::from_str(location) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let mut response = empty(StatusCode::MOVED_PERMANENTLY);
    response.headers_mut().insert(LOCATION, location);
    response
}

fn empty(status: StatusCode) -> Response<Full<Bytes>> {
    with_headers(status, Bytes::new(), 0)
}

/// An answer with the headers every answer carries, and `Content-Length`
/// set to `length`, the body's length, or the file's for a HEAD request.
fn with_headers(status: StatusCode, body: Bytes, length: u64) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(body));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    for (name, value) in HEADERS_ON_EVERY_ANSWER {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    headers.insert(CONTENT_LENGTH, HeaderValue::from(length));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_values() {
        assert_eq!(ACCEPT_PAUSE, Duration::from_millis(100));
    }

    #[test]
    fn mime_types() {
        let cases = [
            ("shinylive/webr/R.wasm", "application/wasm"),
            ("shinylive/webr/library.data.gz", "application/octet-stream"),
            (
                "shinylive/pyodide/x-1.0-py3-none-any.whl",
                "application/octet-stream",
            ),
            ("a.MJS", "text/javascript; charset=utf-8"),
            ("shinylive-sw.js", "text/javascript; charset=utf-8"),
            ("app.json", "application/json"),
            ("LICENSE", "application/octet-stream"),
            ("index.html", "text/html; charset=utf-8"),
            ("style.css", "text/css; charset=utf-8"),
        ];
        for (path, expected) in cases {
            assert_eq!(mime_for(Path::new(path)), expected, "{path}");
        }
    }

    /// A root holding `index.html`, `sub/index.html`, `a.js` and an empty
    /// folder `café`.
    fn root() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let root = tmp.path();
        std::fs::write(root.join("index.html"), "index").expect("write index.html");
        std::fs::create_dir(root.join("sub")).expect("the sub folder");
        std::fs::write(root.join("sub").join("index.html"), "sub").expect("write sub/index.html");
        std::fs::write(root.join("a.js"), "a").expect("write a.js");
        std::fs::create_dir(root.join("café")).expect("the café folder");
        tmp
    }

    #[test]
    fn resolve_rules() {
        let tmp = root();
        let root = tmp.path();
        let redirect = |to: &str| Resolved::Redirect(to.to_owned());
        let cases = [
            ("/", Resolved::File(root.join("index.html"))),
            ("/sub/", Resolved::File(root.join("sub").join("index.html"))),
            ("/sub", redirect("/sub/")),
            ("//sub", redirect("/sub/")),
            ("/sub?x=1", redirect("/sub/?x=1")),
            ("/caf%C3%A9", redirect("/caf%C3%A9/")),
            ("/a.js?v=2", Resolved::File(root.join("a.js"))),
            ("/missing", Resolved::NotFound),
            // A folder without its `index.html`.
            ("/caf%C3%A9/", Resolved::NotFound),
            ("/../x", Resolved::Forbidden),
            ("/sub/%2e%2e/x", Resolved::Forbidden),
            ("/a%00", Resolved::Forbidden),
            ("/a%5Cb", Resolved::Forbidden),
            ("/C:/x", Resolved::Forbidden),
            // A decoded slash would hide a `..` from the segment check.
            ("/sub%2F..%2F..%2Fx", Resolved::Forbidden),
        ];
        for (path, expected) in cases {
            assert_eq!(resolve(root, path), expected, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_root_is_forbidden() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let root = tmp.path().join("site");
        std::fs::create_dir(&root).expect("the site folder");
        std::fs::write(root.join("index.html"), "index").expect("write index.html");
        let outside = tmp.path().join("outside");
        std::fs::create_dir(&outside).expect("the outside folder");
        std::fs::write(outside.join("secret.txt"), "secret").expect("write secret.txt");
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("secret.txt"))
            .expect("link the file");
        std::os::unix::fs::symlink(&outside, root.join("out")).expect("link the folder");
        assert_eq!(resolve(&root, "/secret.txt"), Resolved::Forbidden);
        assert_eq!(resolve(&root, "/out"), Resolved::Forbidden);
        assert_eq!(resolve(&root, "/out/secret.txt"), Resolved::Forbidden);
    }
}
