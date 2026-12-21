use super::*;
use tokio::io::AsyncWriteExt;
use tokio::time::{Instant, sleep};

#[test]
fn stderr_tail_keeps_the_last_bytes() {
    let mut t = StderrTail::new(10);
    t.push_line("abcdef");
    t.push_line("ghijkl");
    assert_eq!(t.text(), "ef\nghijkl\n");
}

#[test]
fn stderr_tail_never_splits_a_character() {
    let mut t = StderrTail::new(2);
    t.push_line("aé");
    assert_eq!(t.text(), "\n");
}

/// The pieces of one line join again, with a `\n` only after the
/// piece that ends it, and the cap still holds.
#[test]
fn a_tail_joins_the_pieces_of_a_line() {
    let mut t = StderrTail::new(100);
    t.push_piece("ab", false);
    t.push_piece("cd", true);
    t.push_piece("e", true);
    assert_eq!(t.text(), "abcd\ne\n");

    let mut t = StderrTail::new(4);
    t.push_piece("abcdef", false);
    t.push_piece("gh", false);
    assert_eq!(t.text(), "efgh");
}

/// Waits up to 5 s for `pending` to hold `want`, and says whether it did.
async fn pending_becomes(pending: &Mutex<String>, want: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while *lock(pending) != want {
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(10)).await;
    }
    true
}

/// After each read the shared text holds the line whose end has not come
/// yet, as `pending_text` gives it, and it is empty once the pipe ends,
/// whose last line goes to `each`.
#[tokio::test]
async fn a_kept_reader_shares_the_pending_line() {
    let (mut writer, pipe) = tokio::io::duplex(64);
    let pending = Arc::new(Mutex::new(String::new()));
    let pieces = Arc::new(Mutex::new(Vec::new()));
    let reader = start_reader_keeping(Some(pipe), Arc::clone(&pending), {
        let pieces = Arc::clone(&pieces);
        move |text: &str, ended: bool| lock(&pieces).push((text.to_owned(), ended))
    });
    let got = |want: &[(&str, bool)]| {
        let want: Vec<(String, bool)> = want.iter().map(|(t, e)| ((*t).to_owned(), *e)).collect();
        assert_eq!(*lock(&pieces), want);
    };

    writer.write_all(b"first\nsec").await.expect("a write");
    assert!(
        pending_becomes(&pending, "sec").await,
        "{:?}",
        lock(&pending)
    );
    got(&[("first", true)]);
    writer.write_all(b"ond\rthi").await.expect("a write");
    assert!(
        pending_becomes(&pending, "thi").await,
        "{:?}",
        lock(&pending)
    );
    got(&[("first", true), ("second", true)]);
    drop(writer);
    reader.await.expect("the reader ends");

    assert_eq!(*lock(&pending), "");
    got(&[("first", true), ("second", true), ("thi", true)]);
}

#[cfg(unix)]
#[test]
fn signal_names() {
    assert_eq!(signal_name(libc::SIGKILL), "SIGKILL");
    assert_eq!(signal_name(libc::SIGTERM), "SIGTERM");
    assert_eq!(signal_name(libc::SIGSEGV), "SIGSEGV");
    assert_eq!(signal_name(libc::SIGBUS), "SIGBUS");
    assert_eq!(signal_name(64), "SIG64");
}

/// A start that asks to break away and fails, for any reason, is
/// tried once more without asking; one that works is not.
#[cfg(windows)]
#[test]
fn a_refused_breakaway_starts_once_more_without_it() {
    let breakaway = CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB;
    let mut tries = Vec::new();
    let started = spawn_breaking_away(|flags| {
        tries.push(flags);
        if flags == breakaway {
            Err(io::Error::from_raw_os_error(5))
        } else {
            Ok(())
        }
    });
    assert!(started.is_ok());
    assert_eq!(tries, [breakaway, CREATE_NO_WINDOW]);

    let mut tries = Vec::new();
    let started = spawn_breaking_away(|flags| {
        tries.push(flags);
        Ok(())
    });
    assert!(started.is_ok());
    assert_eq!(tries, [breakaway]);

    let failed = spawn_breaking_away(|_| Err::<(), _>(io::Error::other("no")));
    assert_eq!(failed.map_err(|err| err.to_string()), Err("no".to_owned()));
}

#[test]
fn windows_exit_codes_are_unsigned() {
    assert_eq!(windows_exit_code(0xC0000005_u32 as i32), 3221225477);
    assert_eq!(windows_exit_code(1), 1);
}

#[test]
fn handles_and_their_waits_can_move_between_tasks() {
    fn shared<T: Clone + Send + Sync + 'static>() {}
    fn send<T: Send>(_: &T) {}
    fn waits_are_send(child: &Supervised) {
        send(&child.exited());
        send(&child.stop(STOP_GRACE));
    }
    shared::<Supervised>();
    let _ = waits_are_send;
}

#[test]
fn pinned_values() {
    assert_eq!(STOP_GRACE, Duration::from_millis(500));
    assert_eq!(STDERR_TAIL_BYTES, 1_048_576);
    assert_eq!(OUTPUT_LINES, 15);
    assert_eq!(OUTPUT_LINE_BYTES, 4096);
    assert_eq!(OUTPUT_WAIT, Duration::from_secs(1));
}

#[test]
fn child_spec_records_environment_and_folder() {
    let spec = ChildSpec::new("r")
        .arg("-e")
        .env("A", "1")
        .env_remove("R_PROFILE")
        .cwd("/w");
    assert_eq!(spec.program, "r");
    assert_eq!(spec.args, ["-e"]);
    assert_eq!(spec.env_value("A"), Some(Some(OsStr::new("1"))));
    assert_eq!(spec.env_value("R_PROFILE"), Some(None));
    assert_eq!(spec.env_value("B"), None);
    assert_eq!(spec.cwd, Some(PathBuf::from("/w")));
}

#[test]
fn the_last_setting_of_a_variable_counts() {
    let spec = ChildSpec::new("r")
        .args(["a", "b"])
        .env("A", "1")
        .envs(vec![
            (OsString::from("A"), None),
            (OsString::from("B"), Some(OsString::from("2"))),
        ]);
    assert_eq!(spec.args, ["a", "b"]);
    assert_eq!(spec.env_value("A"), Some(None));
    assert_eq!(spec.env_value("B"), Some(Some(OsStr::new("2"))));
    let spec = spec.env("A", "3");
    assert_eq!(spec.env_value("A"), Some(Some(OsStr::new("3"))));
    assert_eq!(spec.cwd, None);
}

/// The wrapper's environment in an AppImage mounted at
/// `/tmp/.mount_abc`, whose `AppRun` put its folders in front of
/// `LD_LIBRARY_PATH` and set `PYTHONHOME`.
fn appimage_env(name: &str) -> Option<OsString> {
    match name {
        "APPDIR" => Some("/tmp/.mount_abc"),
        "LD_LIBRARY_PATH" => Some("/tmp/.mount_abc/usr/lib/:/opt/mine:"),
        "PYTHONHOME" => Some("/tmp/.mount_abc/usr/"),
        _ => None,
    }
    .map(OsString::from)
}

fn set(name: &str, value: &str) -> (OsString, Option<OsString>) {
    (OsString::from(name), Some(OsString::from(value)))
}

/// A system or downloaded R and the system tools the wrapper runs from an
/// AppImage get the user's own search paths and no `PYTHONHOME` under
/// APPDIR, after their own changes; on Linux only, whose bundles are
/// AppImages.
#[test]
fn system_children_get_the_users_environment_on_linux_only() {
    use crate::backend::native_r::r_child;
    use crate::download::extract_command;
    use crate::r_launch::rscript_command;
    use crate::runtime_manifest::ArchiveKind;
    use crate::runtimes::RuntimeSource;

    let scrub = [
        set("LD_LIBRARY_PATH", "/opt/mine"),
        (OsString::from("PYTHONHOME"), None),
    ];
    let (archive, staging) = (Path::new("/d/R.tar.gz"), Path::new("/d/staging"));
    for os in [Os::Windows, Os::Mac, Os::Linux] {
        let rscript = OsStr::new(rscript_command(os));
        let specs = [
            r_child(rscript, RuntimeSource::System, Path::new("/w")),
            r_child(rscript, RuntimeSource::Downloaded, Path::new("/w")),
            extract_command(ArchiveKind::TarGz, archive, staging, os),
            extract_command(ArchiveKind::Zip, archive, staging, os),
            ChildSpec::new("dpkg").args(["-s", "libcurl4-openssl-dev"]),
        ];
        for spec in specs {
            let mut expected = spec.env.clone();
            if os == Os::Linux {
                expected.extend(scrub.clone());
            }
            assert_eq!(spec.env_on(os, appimage_env), expected, "{os:?}: {spec:?}");
        }
    }
}

/// The scrub works on the environment the spec leaves the child: a
/// value the spec sets loses the image's entries too, and a variable it
/// removes stays removed.
#[test]
fn the_scrub_reads_what_the_spec_leaves() {
    let own = "/h/lib:/tmp/.mount_abc/usr/share/pyshared/:";
    let spec = ChildSpec::new("python3")
        .env("PYTHONPATH", own)
        .env_remove("PYTHONHOME");
    assert_eq!(
        spec.env_on(Os::Linux, appimage_env),
        [
            set("PYTHONPATH", own),
            (OsString::from("PYTHONHOME"), None),
            set("LD_LIBRARY_PATH", "/opt/mine"),
            set("PYTHONPATH", "/h/lib"),
        ]
    );
}

/// A spec marked as a bundled runtime's keeps the environment the
/// image's `AppRun` set, through every builder.
#[test]
fn a_marked_spec_keeps_the_image_environment() {
    let spec = ChildSpec::new("python3").env("A", "1");
    assert!(!spec.keep_image_env);
    let kept = spec.keep_image_env().arg("-c").env("B", "2").cwd("/w");
    assert!(kept.keep_image_env);
    assert_eq!(
        kept.env_on(Os::Linux, appimage_env),
        [set("A", "1"), set("B", "2")]
    );
}

#[test]
fn the_ring_keeps_the_last_lines_cut_at_4_kib() {
    let long = "é".repeat(2500);
    assert_eq!(long.len(), 5000);
    let line = |n: usize| {
        if n == 18 {
            long.clone()
        } else {
            format!("line {n}")
        }
    };
    let mut ring = OutputRing::new();
    for n in 1..=20 {
        ring.push(&line(n));
    }
    let lines = ring.lines();
    assert_eq!(lines.len(), 15);
    for (kept, n) in lines.iter().zip(6..=20) {
        if n == 18 {
            assert!(kept.len() <= OUTPUT_LINE_BYTES, "{} bytes", kept.len());
            assert!(long.starts_with(kept.as_str()));
            assert_eq!(kept.len(), 4096);
        } else {
            assert_eq!(kept, &line(n));
        }
    }
    assert_eq!(ring.text(), lines.join("\n"));
}

/// A line that is blank after trimming is not kept.
#[test]
fn the_ring_keeps_15_lines_that_are_not_blank() {
    let mut ring = OutputRing::new();
    for n in 1..=20 {
        ring.push(&format!("line {n}"));
        ring.push("  ");
    }
    let last: Vec<String> = (6..=20).map(|n| format!("line {n}")).collect();
    assert_eq!(ring.lines(), last);
}

#[test]
fn a_cut_line_never_ends_inside_a_character() {
    let line = format!("a{}", "é".repeat(2500));
    let mut ring = OutputRing::new();
    ring.push(&line);
    assert_eq!(ring.lines(), [&line[..4095]]);
    assert_eq!(OutputRing::new().text(), "");
}

#[tokio::test]
async fn cancel_pairs() {
    let (handle, cancel) = cancel_pair();
    let copy = cancel.clone();
    let waiting = tokio::spawn(cancel.canceled());
    assert!(!cancel.is_canceled());
    handle.cancel();
    assert!(cancel.is_canceled());
    assert!(copy.is_canceled());
    timeout(Duration::from_millis(100), cancel.canceled())
        .await
        .expect("canceled() completes after a cancel");
    timeout(Duration::from_millis(100), waiting)
        .await
        .expect("a wait made before the cancel completes")
        .expect("the wait ran");

    let never = Cancel::never();
    assert!(!never.is_canceled());
    let waited = timeout(Duration::from_millis(200), never.canceled()).await;
    assert!(waited.is_err(), "Cancel::never() was canceled");
}

#[tokio::test]
async fn a_dropped_handle_never_cancels() {
    let (handle, cancel) = cancel_pair();
    drop(handle);
    let waited = timeout(Duration::from_millis(200), cancel.canceled()).await;
    assert!(waited.is_err(), "canceled without a cancel");
    assert!(!cancel.is_canceled());
}

#[tokio::test]
async fn lines_are_read_past_bytes_that_are_not_utf8() {
    let mut lines = Vec::new();
    read_lines(
        &b"one\r\nt\xffo\n\nlast"[..],
        &mut |line: &str, ended: bool| {
            lines.push((line.to_owned(), ended));
        },
    )
    .await;
    let expected = [
        ("one", true),
        ("t\u{fffd}o", true),
        ("", true),
        ("last", true),
    ];
    assert_eq!(
        lines,
        expected.map(|(text, ended)| (text.to_owned(), ended))
    );
}

#[test]
fn program_names_are_file_names() {
    assert_eq!(program_name(OsStr::new("/opt/R/bin/Rscript")), "Rscript");
    assert_eq!(program_name(OsStr::new("python3")), "python3");
}
