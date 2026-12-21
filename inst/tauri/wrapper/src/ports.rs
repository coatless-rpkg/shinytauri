//! Choosing the port R listens on.

use std::io;
use std::net::{Ipv4Addr, TcpListener};

/// Whether nothing listens on `127.0.0.1:<port>`, found by binding it. The
/// listener is closed again at once.
pub fn is_port_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// The port to use, and the `port_conflict` statuses to show for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortChoice {
    pub port: u16,
    pub conflicts: Vec<PortConflict>,
}

/// One `port_conflict`: the port found taken, the port named next, and the
/// message. `next` is a `u32` because the port after 65535 is named too. R sends only the message; Python also sends the numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortConflict {
    pub attempted: u16,
    pub next: u32,
    pub message: String,
}

/// `preferred` when it is free. Otherwise a port the OS picks, with
/// shinyelectron's two conflicts: the first names `preferred + 1`, which is
/// never tried, and the second names the port picked. The picked port is
/// closed again before the server binds it, so another program could take it
/// first, as in shinyelectron.
pub fn choose_port(preferred: u16) -> io::Result<PortChoice> {
    if is_port_free(preferred) {
        return Ok(PortChoice {
            port: preferred,
            conflicts: Vec::new(),
        });
    }
    let mut conflicts = vec![conflict(preferred, u32::from(preferred) + 1)];
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port();
    conflicts.push(conflict(preferred, port.into()));
    Ok(PortChoice { port, conflicts })
}

/// A `port_conflict` for `attempted`, naming `next`.
fn conflict(attempted: u16, next: u32) -> PortConflict {
    PortConflict {
        attempted,
        next,
        message: format!("Port {attempted} in use, trying {next}..."),
    }
}

#[cfg(test)]
#[path = "unit_tests/ports.rs"]
mod tests;
