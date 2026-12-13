//! The Bioconductor release chooser: reading `config.yaml`, the release
//! rows, the choice and the fetch against the scripted server on 127.0.0.1.

mod common;

use std::time::Duration;

use shinytauri_wrapper::bioc::{
    BIOC_CONFIG_MAX_BYTES, BiocChoice, BiocConfig, PromptList, bioc_repo_release, bioc_repos,
    biocversion_timeout_line, choose_bioc_release, chosen_release_line, fetch_config,
    no_release_message, parse_config, prompt_list, prompt_reads_biocversion, r_minor,
    repos_bioc_release, rows_from_config, saved_rows, with_biocversion,
};
use shinytauri_wrapper::download::{DownloadLimits, client};
use shinytauri_wrapper::manifest::{BiocRelease, BiocStatus, Bioconductor};
use tokio::time::timeout;

use common::http::{Reply, chunked, ok, serve, status};

/// <https://bioconductor.org/config.yaml> as fetched on 2026-12-07: 13,061
/// bytes, MD5 `34438bf1fbd55489b8614d0378c90ce3`, the same file (by its
/// etag) that the research read on 2026-12-06.
const FIXTURE: &str = include_str!("fixtures/bioc-config.yaml");

/// The fixture as read.
fn fixture() -> BiocConfig {
    parse_config(FIXTURE).expect("the saved config.yaml parses")
}

/// One map row: a Bioconductor release and its R version.
fn pair(bioc: &str, r: &str) -> (String, String) {
    (bioc.to_owned(), r.to_owned())
}

/// One release row with its status.
fn row(release: &str, r_version: &str, status: BiocStatus) -> BiocRelease {
    BiocRelease {
        release: release.to_owned(),
        r_version: r_version.to_owned(),
        status,
    }
}

#[test]
fn parses_the_saved_config() {
    let cfg = fixture();
    assert_eq!(cfg.release, "3.24");
    assert_eq!(cfg.devel, "3.25");
    assert_eq!(cfg.map.len(), 45);
    assert_eq!(cfg.map.first(), Some(&pair("1.6", "2.1")));
    assert_eq!(cfg.map.last(), Some(&pair("3.25", "4.7")));
    // The one row with a trailing comment (config.yaml:147).
    let row_2_11 = cfg.map.iter().find(|(bioc, _)| bioc == "2.11");
    assert_eq!(row_2_11, Some(&pair("2.11", "2.15")));
}

#[test]
fn statuses_from_the_config() {
    let mut cfg = fixture();
    let rows = rows_from_config(&cfg);
    assert_eq!(rows.len(), 45);
    for row in &rows {
        let expected = match row.release.as_str() {
            "3.24" => BiocStatus::Release,
            "3.25" => BiocStatus::Devel,
            _ => BiocStatus::OutOfDate,
        };
        assert_eq!(row.status, expected, "{row:?}");
    }
    // Kept as text: 3.10 does not become 3.1.
    assert!(rows.contains(&row("3.10", "3.6", BiocStatus::OutOfDate)));

    cfg.map.push(pair("3.26", "4.7"));
    let rows = rows_from_config(&cfg);
    assert_eq!(rows.last(), Some(&row("3.26", "4.7", BiocStatus::Future)));
}

/// A small config.yaml with `map` as the lines after the map's key.
fn small(map: &str) -> String {
    format!(
        "release_version: \"3.24\"\ndevel_version: \"3.25\"\nr_ver_for_bioc_ver:\n{map}# next\nrelease_dates:\n  \"1.0\": \"1/5/2001\"\n"
    )
}

#[test]
fn reader_rules() {
    // Blank lines inside the map are skipped, not the map's end.
    let cfg = parse_config(&small("  \"3.23\": \"4.6\"\n\n   \n  \"3.24\": \"4.6\"\n")).unwrap();
    assert_eq!(cfg.map, vec![pair("3.23", "4.6"), pair("3.24", "4.6")]);

    // The first release_version line wins.
    let cfg = parse_config(&format!(
        "{}release_version: \"3.99\"\n",
        small("  \"3.24\": \"4.6\"\n")
    ))
    .unwrap();
    assert_eq!(cfg.release, "3.24");

    // A row that is not two release numbers is skipped.
    let cfg = parse_config(&small("  \"4.x\": \"4.6\"\n  \"3.24\": \"4.6\"\n")).unwrap();
    assert_eq!(cfg.map, vec![pair("3.24", "4.6")]);

    // The rows stop at the first unindented line: release_dates' rows are
    // not read.
    let text = "release_version: \"3.24\"\ndevel_version: \"3.25\"\nr_ver_for_bioc_ver:\n  \"3.24\": \"4.6\"\nrelease_dates:\n  \"3.25\": \"4.7\"\n";
    assert_eq!(parse_config(text).unwrap().map, vec![pair("3.24", "4.6")]);

    // No map rows, or no map at all.
    assert!(parse_config(&small("")).is_err());
    assert!(parse_config("release_version: \"3.24\"\ndevel_version: \"3.25\"\n").is_err());

    // A release that is not a release number, and no devel line.
    let map = "r_ver_for_bioc_ver:\n  \"3.24\": \"4.6\"\n";
    let named = format!("release_version: \"devel\"\ndevel_version: \"3.25\"\n{map}");
    assert!(parse_config(&named).is_err());
    let no_devel = format!("release_version: \"3.24\"\n{map}");
    assert!(parse_config(&no_devel).is_err());

    // CRLF line ends, as a Windows checkout may give, read the same. The
    // fixture may already have them, so it is made LF first.
    let lf = FIXTURE.replace("\r\n", "\n");
    let crlf = lf.replace('\n', "\r\n");
    assert_eq!(parse_config(&crlf).unwrap(), parse_config(&lf).unwrap());
    assert_eq!(parse_config(&crlf).unwrap(), fixture());
}

#[test]
fn the_chooser_table() {
    let rows = rows_from_config(&fixture());
    let cases: [(&str, Option<&str>, BiocChoice); 8] = [
        ("4.4", None, BiocChoice::OutOfDate("3.20".into())),
        ("4.5", None, BiocChoice::OutOfDate("3.22".into())),
        ("4.6", None, BiocChoice::Release("3.24".into())),
        ("4.6", Some("3.23"), BiocChoice::Keep("3.23".into())),
        // 3.25 goes with R 4.7, so it is ignored.
        ("4.6", Some("3.25"), BiocChoice::Release("3.24".into())),
        ("4.7", None, BiocChoice::Devel("3.25".into())),
        ("4.8", None, BiocChoice::NoRelease),
        // 3.10 is newer than 3.9.
        ("3.6", None, BiocChoice::OutOfDate("3.10".into())),
    ];
    for (minor, biocversion, expected) in cases {
        assert_eq!(
            choose_bioc_release(minor, &rows, biocversion),
            expected,
            "R {minor}, BiocVersion {biocversion:?}"
        );
    }
    assert_eq!(choose_bioc_release("4.6", &[], None), BiocChoice::NoRelease);
}

#[test]
fn keep_needs_a_known_status() {
    let rows = [
        row("3.23", "4.6", BiocStatus::Future),
        row("3.24", "4.6", BiocStatus::Release),
    ];
    assert_eq!(
        choose_bioc_release("4.6", &rows, Some("3.23")),
        BiocChoice::Release("3.24".into())
    );
    let unknown = [row("3.23", "4.6", BiocStatus::Unknown)];
    assert_eq!(
        choose_bioc_release("4.6", &unknown, Some("3.23")),
        BiocChoice::NoRelease
    );
}

#[test]
fn saved_rows_are_checked_too() {
    let saved = Bioconductor {
        per_user: true,
        release_at_build: None,
        releases: vec![
            row("3.x", "4.6", BiocStatus::OutOfDate),
            row("3.24", "4.6", BiocStatus::Release),
            row("3.23", "4.6/../x", BiocStatus::OutOfDate),
        ],
    };
    assert_eq!(
        saved_rows(&saved),
        vec![row("3.24", "4.6", BiocStatus::Release)]
    );
}

#[test]
fn repos_in_order() {
    assert_eq!(
        bioc_repos("3.24", &["https://cloud.r-project.org".to_owned()]),
        vec![
            "https://cloud.r-project.org",
            "https://bioconductor.org/packages/3.24/bioc",
            "https://bioconductor.org/packages/3.24/data/annotation",
            "https://bioconductor.org/packages/3.24/data/experiment",
        ]
    );
}

#[test]
fn r_minor_takes_two_parts() {
    assert_eq!(r_minor("4.6.2").as_deref(), Some("4.6"));
    assert_eq!(r_minor("4.10.1").as_deref(), Some("4.10"));
    assert_eq!(r_minor("4"), None);
    assert_eq!(r_minor(""), None);
}

/// The download client with plain HTTP allowed, for the server on
/// 127.0.0.1.
fn local_client() -> reqwest::Client {
    client(&DownloadLimits {
        allow_http: true,
        ..DownloadLimits::default()
    })
    .expect("a client")
}

#[tokio::test]
async fn fetch_reads_a_good_answer() {
    let server = serve(vec![ok(FIXTURE.as_bytes())]);
    let url = server.url("/config.yaml");
    let cfg = fetch_config(&local_client(), &url, Duration::from_secs(10))
        .await
        .expect("the saved config.yaml");
    assert_eq!(cfg.release, "3.24");
    assert_eq!(cfg, fixture());
}

#[tokio::test]
async fn fetch_fails_on_404_silence_and_bad_bytes() {
    let limit = Duration::from_secs(10);

    let missing = serve(vec![status(404)]);
    let err = fetch_config(&local_client(), &missing.url("/config.yaml"), limit)
        .await
        .unwrap_err();
    assert!(err.contains("404"), "{err}");

    let silent = serve(vec![Reply::Hold]);
    let err = timeout(
        Duration::from_secs(2),
        fetch_config(
            &local_client(),
            &silent.url("/config.yaml"),
            Duration::from_millis(500),
        ),
    )
    .await
    .expect("the limit ends the fetch")
    .unwrap_err();
    assert!(err.contains("500ms"), "{err}");

    let garbled = serve(vec![ok(&[0xff, 0xfe])]);
    let err = fetch_config(&local_client(), &garbled.url("/config.yaml"), limit)
        .await
        .unwrap_err();
    assert!(err.contains("UTF-8"), "{err}");
}

#[test]
fn no_release_text() {
    assert_eq!(
        no_release_message(Some("4.8.0")),
        "This app needs Bioconductor packages, but Bioconductor has no release for R 4.8.0. Install an R version that Bioconductor supports, or ask the developer."
    );
    assert_eq!(
        no_release_message(None),
        "This app needs Bioconductor packages, but it could not read the version of R, so it cannot tell which Bioconductor release to install from. Check that R starts on this computer, or ask the developer."
    );
}

#[test]
fn the_chosen_release_line() {
    let source = "https://bioconductor.org/config.yaml";
    let line = |choice: BiocChoice| chosen_release_line(&choice, "4.6", source);
    assert_eq!(
        line(BiocChoice::Keep("3.23".into())).as_deref(),
        Some("Using Bioconductor 3.23 for R 4.6 (kept from the installed BiocVersion)")
    );
    assert_eq!(
        line(BiocChoice::Release("3.24".into())).as_deref(),
        Some(
            "Using Bioconductor 3.24 for R 4.6 (releases from https://bioconductor.org/config.yaml)"
        )
    );
    assert_eq!(
        line(BiocChoice::OutOfDate("3.22".into())).as_deref(),
        Some(
            "Using Bioconductor 3.22 for R 4.6 (releases from https://bioconductor.org/config.yaml)"
        )
    );
    assert_eq!(
        line(BiocChoice::Devel("3.25".into())).as_deref(),
        Some(
            "Using Bioconductor 3.25 for R 4.6 (releases from https://bioconductor.org/config.yaml)"
        )
    );
    assert_eq!(line(BiocChoice::NoRelease), None);
}

#[tokio::test]
async fn fetch_refuses_more_than_1_mib() {
    let limit = Duration::from_secs(10);

    // Refused by its Content-Length, before the body is read.
    let long = serve(vec![ok(&vec![b'#'; BIOC_CONFIG_MAX_BYTES + 1])]);
    let url = long.url("/config.yaml");
    let err = fetch_config(&local_client(), &url, limit)
        .await
        .unwrap_err();
    assert_eq!(err, format!("{url} sent more than 1 MiB"));

    // No Content-Length: refused once the chunks pass the cap.
    let cap = vec![b'#'; BIOC_CONFIG_MAX_BYTES];
    let streamed = serve(vec![chunked(&[&cap, b"#"])]);
    let url = streamed.url("/config.yaml");
    let err = fetch_config(&local_client(), &url, limit)
        .await
        .unwrap_err();
    assert_eq!(err, format!("{url} sent more than 1 MiB"));
}

#[tokio::test]
async fn a_config_of_exactly_1_mib_is_read() {
    // The saved file, then a comment line that fills it to the cap.
    let fill = BIOC_CONFIG_MAX_BYTES - FIXTURE.len() - 2;
    let body = format!("{FIXTURE}#{}\n", "x".repeat(fill));
    assert_eq!(body.len(), BIOC_CONFIG_MAX_BYTES);
    let server = serve(vec![ok(body.as_bytes())]);
    let cfg = fetch_config(
        &local_client(),
        &server.url("/config.yaml"),
        Duration::from_secs(10),
    )
    .await
    .expect("a config.yaml of exactly 1 MiB");
    assert_eq!(cfg, fixture());
}

#[test]
fn bioc_repo_release_rows() {
    let release = |url: &str| bioc_repo_release(url);
    assert_eq!(
        release("https://bioconductor.org/packages/3.24/data/annotation").as_deref(),
        Some("3.24")
    );
    assert_eq!(
        release("http://www.bioconductor.org/packages/3.22/bioc").as_deref(),
        Some("3.22")
    );
    for url in [
        "https://cloud.r-project.org",
        "https://mirror.example/packages/3.24/bioc",
        "https://bioconductor.org/packages/release/bioc",
        "https://bioconductor.org/packages/3.24",
    ] {
        assert_eq!(release(url), None, "{url}");
    }
}

#[test]
fn repos_bioc_release_takes_the_first() {
    let cran = "https://cloud.r-project.org".to_owned();
    let repos = [
        cran.clone(),
        "https://bioconductor.org/packages/3.23/bioc".to_owned(),
        "https://bioconductor.org/packages/3.24/bioc".to_owned(),
    ];
    assert_eq!(repos_bioc_release(&repos).as_deref(), Some("3.23"));
    assert_eq!(repos_bioc_release(&[cran]), None);
}

/// `installed` is the release as `biocversion_release()` gives it.
#[test]
fn with_biocversion_rows() {
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(|&n| n.to_owned()).collect() };
    let missing = names(&["rematch"]);
    let first = names(&["BiocVersion", "rematch"]);
    assert_eq!(with_biocversion(&missing, Some("3.24"), None), first);
    assert_eq!(
        with_biocversion(&missing, Some("3.24"), Some("3.23")),
        first
    );
    assert_eq!(
        with_biocversion(&missing, Some("3.24"), Some("3.24")),
        missing
    );
    let holds = names(&["rematch", "BiocVersion"]);
    assert_eq!(with_biocversion(&holds, Some("3.24"), None), holds);
    assert_eq!(with_biocversion(&missing, None, None), missing);
}

/// The four steps. `installed` is the release as `biocversion_release()` gives
/// it.
#[test]
fn prompt_list_steps() {
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(|&n| n.to_owned()).collect() };
    let list = |listed: &[&str], maybe: &[&str]| PromptList {
        listed: names(listed),
        maybe: names(maybe),
    };
    let missing = names(&["rematch"]);
    let per_user_field = Bioconductor {
        per_user: true,
        release_at_build: None,
        releases: vec![row("3.23", "4.6", BiocStatus::Release)],
    };
    let no_rows = Bioconductor {
        releases: vec![],
        ..per_user_field.clone()
    };

    // Step 1: no per-user field and no address, or BiocVersion listed
    // already, and nothing is read.
    assert!(!prompt_reads_biocversion(&missing, None, None));
    assert_eq!(
        prompt_list(&missing, None, None, None, Some("4.6.2")),
        list(&["rematch"], &[])
    );
    let holds = names(&["BiocVersion", "rematch"]);
    assert!(!prompt_reads_biocversion(
        &holds,
        Some(&per_user_field),
        Some("3.24")
    ));
    assert_eq!(
        prompt_list(&holds, Some(&per_user_field), None, None, Some("4.6.2")),
        list(&["BiocVersion", "rematch"], &[])
    );
    assert!(prompt_reads_biocversion(
        &missing,
        Some(&per_user_field),
        None
    ));
    assert!(prompt_reads_biocversion(&missing, None, Some("3.24")));

    // Step 2: no BiocVersion in the library.
    assert_eq!(
        prompt_list(&missing, Some(&per_user_field), None, None, Some("4.6.2")),
        list(&["BiocVersion", "rematch"], &[])
    );

    // Step 3: with no R version, or no saved rows, the per-user pick cannot
    // be made, so BiocVersion is named as maybe.
    assert_eq!(
        prompt_list(
            &["rematch".into()],
            Some(&per_user_field),
            None,
            Some("3.23"),
            None
        ),
        PromptList {
            listed: vec!["rematch".into()],
            maybe: vec!["BiocVersion".into()]
        }
    );
    assert_eq!(
        prompt_list(
            &["rematch".into()],
            Some(&no_rows),
            None,
            Some("3.23"),
            Some("4.6.2")
        ),
        PromptList {
            listed: vec!["rematch".into()],
            maybe: vec!["BiocVersion".into()]
        }
    );

    // Step 4: the pick, or the address, and the library's BiocVersion.
    assert_eq!(
        prompt_list(
            &missing,
            Some(&per_user_field),
            None,
            Some("3.23"),
            Some("4.6.2")
        ),
        list(&["rematch"], &[])
    );
    assert_eq!(
        prompt_list(
            &missing,
            Some(&per_user_field),
            None,
            Some("3.20"),
            Some("4.6.2")
        ),
        list(&["BiocVersion", "rematch"], &[])
    );
    assert_eq!(
        prompt_list(&missing, None, Some("3.24"), Some("3.24"), None),
        list(&["rematch"], &[])
    );
}

/// The WARN line of a BiocVersion probe that reached its limit.
#[test]
fn the_biocversion_timeout_line() {
    assert_eq!(
        biocversion_timeout_line(Duration::from_secs(30)),
        "R did not report the installed BiocVersion within 30 seconds; going on as if it is not installed"
    );
    assert_eq!(
        biocversion_timeout_line(Duration::from_secs(1)),
        "R did not report the installed BiocVersion within 1 second; going on as if it is not installed"
    );
}
