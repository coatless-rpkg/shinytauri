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
