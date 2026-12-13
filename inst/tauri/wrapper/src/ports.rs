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
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A port nothing listens on: the OS picks it, and it is closed again.
    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[test]
    fn a_free_port_is_kept() {
        let port = free_port();
        assert_eq!(
            choose_port(port).unwrap(),
            PortChoice {
                port,
                conflicts: vec![]
            }
        );
    }

    #[test]
    fn a_taken_port_reports_two_conflicts() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = held.local_addr().unwrap().port();
        assert!(!is_port_free(a));

        let choice = choose_port(a).unwrap();
        let b = choice.port;
        assert_eq!(
            choice.conflicts,
            vec![
                PortConflict {
                    attempted: a,
                    next: a as u32 + 1,
                    message: format!("Port {a} in use, trying {}...", a as u32 + 1),
                },
                PortConflict {
                    attempted: a,
                    next: b as u32,
                    message: format!("Port {a} in use, trying {b}..."),
                },
            ]
        );
        assert_ne!(b, a);
        assert!(is_port_free(b));
    }

    #[test]
    fn the_port_after_65535_is_named_65536() {
        let Ok(_held) = TcpListener::bind("127.0.0.1:65535") else {
            eprintln!("skipped: port 65535 is in use elsewhere");
            return;
        };
        let choice = choose_port(65535).unwrap();
        assert_eq!(choice.conflicts[0].attempted, 65535);
        assert_eq!(choice.conflicts[0].next, 65536);
        assert_eq!(
            choice.conflicts[0].message,
            "Port 65535 in use, trying 65536..."
        );
    }
}
