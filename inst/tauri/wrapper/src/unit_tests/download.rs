use std::fmt;

use super::*;

/// An error with a fixed text and an optional cause.
#[derive(Debug)]
struct Layer {
    text: &'static str,
    source: Option<Box<dyn Error + Send + Sync>>,
}

impl Layer {
    fn new(text: &'static str, source: Option<Box<dyn Error + Send + Sync>>) -> Layer {
        Layer { text, source }
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.text)
    }
}

impl Error for Layer {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|err| err as &(dyn Error + 'static))
    }
}

#[test]
fn pinned_values() {
    assert_eq!(STALL_LIMIT, Duration::from_secs(60));
    assert_eq!(DOWNLOAD_ATTEMPTS, 3);
    assert_eq!(RETRY_DELAY, Duration::from_secs(2));
    assert_eq!(ONLINE_LIMIT, Duration::from_secs(5));
    assert_eq!(MAX_REDIRECTS, 5);
    assert_eq!(RENAME_RETRY_LIMIT, Duration::from_secs(30));
    assert_eq!(PART_MAX_AGE, Duration::from_secs(86_400));
    assert_eq!(RENAME_FIRST_WAIT, Duration::from_millis(10));
    assert_eq!(RENAME_LONGEST_WAIT, Duration::from_secs(2));
    assert_eq!(USER_AGENT, "shinytauri");
    assert_eq!(
        DownloadLimits::default(),
        DownloadLimits {
            stall: Duration::from_secs(60),
            attempts: 3,
            retry_delay: Duration::from_secs(2),
            online: Duration::from_secs(5),
            rename_retry: Duration::from_secs(30),
            allow_http: false,
        }
    );
}

/// `spec`'s program and arguments, as text.
fn command_line(spec: &ChildSpec) -> Vec<String> {
    std::iter::once(&spec.program)
        .chain(&spec.args)
        .map(|part| part.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn extract_commands_are_exact() {
    let archive = Path::new("/h/R-4.6.2.part-1-0a.download");
    let staging = Path::new("/h/R-4.6.2.part-1-0a");
    let (a, s) = ("/h/R-4.6.2.part-1-0a.download", "/h/R-4.6.2.part-1-0a");
    for os in [Os::Mac, Os::Linux] {
        let tar = extract_command(ArchiveKind::TarGz, archive, staging, os);
        assert_eq!(command_line(&tar), ["tar", "-xzf", a, "-C", s]);
        let zip = extract_command(ArchiveKind::Zip, archive, staging, os);
        assert_eq!(command_line(&zip), ["unzip", "-q", a, "-d", s]);
    }
    let pkg = extract_command(ArchiveKind::Pkg, archive, staging, Os::Mac);
    assert_eq!(
        command_line(&pkg),
        ["/usr/sbin/pkgutil", "--expand-full", a, s]
    );

    // Windows names its own bsdtar, read from `SystemRoot` as the
    // wrapper reads it.
    let mut tar_exe = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    tar_exe.push("\\System32\\tar.exe");
    let tar_exe = tar_exe.to_string_lossy().into_owned();
    let tar = extract_command(ArchiveKind::TarGz, archive, staging, Os::Windows);
    assert_eq!(command_line(&tar), [tar_exe.as_str(), "-xzf", a, "-C", s]);
    let zip = extract_command(ArchiveKind::Zip, archive, staging, Os::Windows);
    assert_eq!(command_line(&zip), [tar_exe.as_str(), "-xf", a, "-C", s]);
    assert_eq!(
        windows_tar(None),
        OsString::from("C:\\Windows\\System32\\tar.exe")
    );
    assert_eq!(
        windows_tar(Some(OsString::from("D:\\Win"))),
        OsString::from("D:\\Win\\System32\\tar.exe")
    );

    // The inherited environment and working folder.
    for spec in [tar, zip, pkg] {
        assert!(spec.env.is_empty());
        assert_eq!(spec.cwd, None);
    }
}

#[test]
fn rename_waits_follow_fibonacci_and_stop() {
    let waits = rename_waits(Duration::from_secs(30));
    let ms: Vec<u128> = waits.iter().map(Duration::as_millis).collect();
    assert_eq!(ms[..6], [10, 10, 20, 30, 50, 80]);
    assert!(waits.iter().all(|wait| *wait <= Duration::from_secs(2)));
    let sum: Duration = waits.iter().sum();
    assert!(sum >= Duration::from_secs(30), "{sum:?}");
    assert!(sum < Duration::from_secs(32), "{sum:?}");
    assert!(rename_waits(Duration::ZERO).is_empty());
}

/// A tool run that ended as `end`, with `ring` as its last lines.
fn tool_run(end: ToolEnd, ring: &[&str]) -> ToolRun {
    ToolRun {
        end,
        stdout: String::new(),
        ring: ring.iter().map(|line| (*line).to_owned()).collect(),
    }
}

/// The reason of a failed `tool_result`.
fn tool_reason(spec: &ChildSpec, run: ToolRun) -> String {
    match tool_result(spec, run) {
        Err(Failure::Failed { reason, stderr }) => {
            assert_eq!(stderr, reason);
            reason
        }
        other => panic!("not a failure: {other:?}"),
    }
}

#[test]
fn tool_failures_name_the_command() {
    let tar = extract_command(
        ArchiveKind::TarGz,
        Path::new("/a"),
        Path::new("/s"),
        Os::Linux,
    );
    let exited = |code, signal: Option<&str>| {
        ToolEnd::Exited(ExitInfo {
            code,
            signal: signal.map(str::to_owned),
        })
    };
    assert_eq!(
        tool_result(&tar, tool_run(exited(Some(0), None), &["x"])),
        Ok(())
    );
    assert_eq!(
        tool_reason(
            &tar,
            tool_run(
                exited(Some(2), None),
                &["", "  gzip: not in gzip format", "tar: exiting  "]
            )
        ),
        "tar -xzf /a -C /s\nExit code: 2\nOutput:\ngzip: not in gzip format\ntar: exiting"
    );
    assert_eq!(
        tool_reason(&tar, tool_run(exited(None, Some("SIGKILL")), &[" "])),
        "tar -xzf /a -C /s\nExit code: SIGKILL\n(no output captured)"
    );
    assert_eq!(
        tool_result(&tar, tool_run(ToolEnd::Canceled, &[])),
        Err(Failure::Canceled)
    );

    // A tool looked for on the PATH gets the hint; a full path does not.
    let unzip = extract_command(
        ArchiveKind::Zip,
        Path::new("/a"),
        Path::new("/s"),
        Os::Linux,
    );
    let missing = || ToolEnd::NotStarted("No such file or directory (os error 2)".to_owned());
    assert_eq!(
        tool_reason(&unzip, tool_run(missing(), &[])),
        "Could not start unzip: No such file or directory (os error 2). \
             Install unzip and try again."
    );
    let pkg = extract_command(ArchiveKind::Pkg, Path::new("/a"), Path::new("/s"), Os::Mac);
    assert_eq!(
        tool_reason(&pkg, tool_run(missing(), &[])),
        "Could not start /usr/sbin/pkgutil: No such file or directory (os error 2)"
    );
}

#[test]
fn part_names_are_new_siblings_with_the_pid() {
    let install_path = Path::new("/h/.shinytauri/runtimes/R-4.6.2");
    let first = part_name(install_path);
    let second = part_name(install_path);
    assert_ne!(first, second);
    let prefix = format!("R-4.6.2.part-{}-", std::process::id());
    for part in [&first, &second] {
        assert_eq!(part.parent(), install_path.parent());
        let name = part.file_name().unwrap().to_str().unwrap();
        let hex = name
            .strip_prefix(&prefix)
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(hex.len(), 16, "{name}");
        assert!(
            hex.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "{name}"
        );
    }
    // A trailing separator does not put the name inside the folder.
    let trailing = part_name(Path::new("/h/R-4.6.2/"));
    assert_eq!(trailing.parent(), Some(Path::new("/h")));
}

#[test]
fn random_hex16_gives_fresh_lowercase_hex() {
    let (first, second) = (random_hex16(), random_hex16());
    for hex in [&first, &second] {
        assert_eq!(hex.len(), 16, "{hex}");
        assert!(
            hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{hex}"
        );
    }
    assert_ne!(first, second);
}

#[test]
fn the_stall_text() {
    assert_eq!(
        stall_text(Duration::from_secs(60)),
        "Download stalled: no data for 60 seconds"
    );
    assert_eq!(
        stall_text(Duration::from_millis(100)),
        "Download stalled: no data for 0.1 seconds"
    );
}

#[test]
fn percent_rounds() {
    assert_eq!(percent(1, 3), 33);
    assert_eq!(percent(2, 3), 67);
    assert_eq!(percent(1000, 1000), 100);
}

#[test]
fn is_tls_failure_finds_a_wrapped_rustls_error() {
    let wrapped = io::Error::other(rustls::Error::General("x".into()));
    assert!(is_tls_failure(&wrapped));
    assert!(!is_tls_failure(&io::Error::other("plain")));
    // Deeper in the chain, as reqwest holds it.
    let outer = Layer::new(
        "error sending request",
        Some(Box::new(Layer::new(
            "client error (Connect)",
            Some(Box::new(wrapped)),
        ))),
    );
    assert!(is_tls_failure(&outer));
    let plain = Layer::new(
        "error sending request",
        Some(Box::new(io::Error::other("plain"))),
    );
    assert!(!is_tls_failure(&plain));
}

#[test]
fn error_chain_drops_repeats() {
    let repeated = Layer::new(
        "same",
        Some(Box::new(Layer::new(
            "same",
            Some(Box::new(Layer::new("root", None))),
        ))),
    );
    assert_eq!(error_chain(&repeated), "same: root");
    // Only a repeat of the part just before is left out.
    let apart = Layer::new(
        "a",
        Some(Box::new(Layer::new(
            "b",
            Some(Box::new(Layer::new("a", None))),
        ))),
    );
    assert_eq!(error_chain(&apart), "a: b: a");
}

#[test]
fn redirect_checks() {
    assert_eq!(
        redirect_check("http://x/", 1, false),
        Err("Refusing to download over plain HTTP: http://x/".to_owned())
    );
    assert_eq!(redirect_check("http://x/", 1, true), Ok(()));
    assert_eq!(redirect_check("https://x/", 1, false), Ok(()));
    assert_eq!(redirect_check("https://x/", 5, false), Ok(()));
    assert_eq!(
        redirect_check("https://x/", 6, false),
        Err("Too many redirects while downloading runtime".to_owned())
    );
}

#[test]
fn a_url_that_cannot_be_read_is_not_called_plain_http() {
    // A typo in a `https` URL gets its own text, whether or not plain
    // HTTP is allowed.
    for allow_http in [false, true] {
        assert_eq!(
            redirect_check("https://host:70000/R.tar.gz", 1, allow_http),
            Err("Invalid download URL https://host:70000/R.tar.gz: invalid port number".to_owned())
        );
    }
    // Every scheme that is not `https` is refused; the scheme is read
    // without regard to case.
    assert_eq!(
        redirect_check("ftp://x/", 1, false),
        Err("Refusing to download over plain HTTP: ftp://x/".to_owned())
    );
    assert_eq!(redirect_check("HTTPS://x/", 1, false), Ok(()));
}
