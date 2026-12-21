use super::*;

/// The file the tests name in the warnings.
const SHOWN: &str = "res/apps-manifest.json";
/// A shinylive app with id `a`.
const LIVE: &str = r#"{"id":"a","name":"A","runtime_strategy":"shinylive"}"#;

/// The resources folder the tests read against.
fn res() -> PathBuf {
    PathBuf::from("res")
}

/// `res` with these segments joined.
fn under_res(segments: &[&str]) -> PathBuf {
    segments
        .iter()
        .fold(res(), |path, segment| path.join(segment))
}

fn parse(json: &str) -> Result<AppsManifest, String> {
    parse_apps_manifest(json, &res(), SHOWN)
}

fn reads(json: &str) -> AppsManifest {
    parse(json).unwrap_or_else(|reason| panic!("{json} was refused: {reason}"))
}

/// A manifest with schema version "2" and the apps whose JSON texts are
/// given.
fn manifest_of(apps: &[&str]) -> String {
    format!(r#"{{"schema_version":"2","apps":[{}]}}"#, apps.join(","))
}

/// The parser's own message for `json`.
fn parser_message(json: &str) -> String {
    serde_json::from_str::<Value>(json).unwrap_err().to_string()
}

#[test]
fn each_rule_refuses_with_its_reason() {
    let cases: Vec<(String, String)> = [
            // Does not parse
            ("{".to_string(), format!("not valid JSON: {}", parser_message("{"))),
            // apps missing, not an array, or empty
            (
                r#"{"schema_version":"2"}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":null}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":{"a":{}}}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":"a"}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":[]}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                "[1]".to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            // No text id
            (
                manifest_of(&[r#"{"name":"A","runtime_strategy":"shinylive"}"#]),
                "app 1 has no text id".to_string(),
            ),
            (
                manifest_of(&[LIVE, r#"{"id":7,"name":"B","runtime_strategy":"shinylive"}"#]),
                "app 2 has no text id".to_string(),
            ),
            (
                manifest_of(&[r#"{"id":null,"name":"A","runtime_strategy":"shinylive"}"#]),
                "app 1 has no text id".to_string(),
            ),
            (manifest_of(&["1"]), "app 1 has no text id".to_string()),
            // No text name
            (
                manifest_of(&[r#"{"id":"a","runtime_strategy":"shinylive"}"#]),
                r#"app "a" has no text name"#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"a","name":null,"runtime_strategy":"shinylive"}"#]),
                r#"app "a" has no text name"#.to_string(),
            ),
            // A member that must be text is not
            (
                manifest_of(&[r#"{"id":"a","name":"A","type":3,"runtime_strategy":"shinylive"}"#]),
                r#"app "a": type is not text"#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":3}}"#,
                ]),
                r#"app "a": serve.kind is not text"#.to_string(),
            ),
            (
                format!(r#"{{"schema_version":"2","default_type":3,"apps":[{LIVE}]}}"#),
                "default_type is not text".to_string(),
            ),
            (
                format!(r#"{{"schema_version":"2","runtime_strategy":{{}},"apps":[{LIVE}]}}"#),
                "runtime_strategy is not text".to_string(),
            ),
            // serve present and not an object
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":"x"}"#,
                ]),
                r#"app "a": serve is not an object"#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":[]}"#]),
                r#"app "a": serve is not an object"#.to_string(),
            ),
            // id breaks the id rule
            (
                manifest_of(&[r#"{"id":"a b","name":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "a b": id cannot name a folder and a web address"#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"ShinyLive","name":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "ShinyLive": id is reserved for the files every shinylive app shares"#
                    .to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"con","name":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "con": id is a reserved file name on Windows"#.to_string(),
            ),
            // serve.subdir breaks the id rule
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"x/y"}}"#,
                ]),
                r#"app "a": serve.subdir "x/y" cannot name a folder and a web address"#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"shinylive"}}"#,
                ]),
                r#"app "a": serve.subdir "shinylive" is reserved for the files every shinylive app shares"#
                    .to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"LPT1"}}"#,
                ]),
                r#"app "a": serve.subdir "LPT1" is a reserved file name on Windows"#.to_string(),
            ),
            // Two ids equal ignoring case
            (
                manifest_of(&[LIVE, r#"{"id":"A","name":"B","runtime_strategy":"shinylive"}"#]),
                r#"apps "a" and "A" have ids equal ignoring case"#.to_string(),
            ),
            (
                manifest_of(&[LIVE, LIVE]),
                r#"apps "a" and "a" have ids equal ignoring case"#.to_string(),
            ),
            // Unknown kind
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":"wasm"}}"#,
                ]),
                r#"app "a": serve.kind "wasm" is not shinylive, container or native"#.to_string(),
            ),
            // Kind and strategy disagree
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"system","serve":{"kind":"shinylive"}}"#,
                ]),
                r#"app "a": kind "shinylive" does not fit runtime_strategy "system""#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"bundled","serve":{"kind":"container","path":"src/apps/a"}}"#,
                ]),
                r#"app "a": kind "container" does not fit runtime_strategy "bundled""#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"a","name":"A","serve":{"kind":"native","path":"src/apps/a"}}"#]),
                r#"app "a": kind "native" does not fit runtime_strategy none"#.to_string(),
            ),
            // A folder value is refused
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"system","serve":{"path":"src"}}"#,
                ]),
                r#"app "a": serve.path "src" does not name a folder under resources"#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"site":"../site"}}"#,
                ]),
                r#"app "a": serve.site "../site" does not name a folder under resources"#
                    .to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"container","path":"/apps/a"}"#,
                ]),
                r#"app "a": path "/apps/a" does not name a folder under resources"#.to_string(),
            ),
            // A native or container app with no folder
            (
                manifest_of(&[r#"{"id":"a","name":"A","runtime_strategy":"system"}"#]),
                r#"app "a": no serve.path, serve.site or path"#.to_string(),
            ),
            // Two shinylive sites
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"site":"src/one"}}"#,
                    r#"{"id":"b","name":"B","runtime_strategy":"shinylive","serve":{"site":"src/two"}}"#,
                ]),
                r#"apps "a" and "b" name different shinylive sites"#.to_string(),
            ),
        ]
        .into();
    for (json, reason) in &cases {
        assert_eq!(parse(json).as_ref(), Err(reason), "{json}");
    }
}

/// R's sitrep refuses a hand edit that its JSON reader would accept:
/// comments and a byte-order mark (`R/suite.R`). The wrapper's parser
/// refuses them too, with its own message.
#[test]
fn comments_and_a_byte_order_mark_are_not_json() {
    let one_app = manifest_of(&[LIVE]);
    for json in [
        format!("// added by hand\n{one_app}"),
        one_app.replace(r#""apps":"#, r#"/* one app */ "apps":"#),
        format!("\u{feff}{one_app}"),
    ] {
        let reason = parse(&json).unwrap_err();
        assert_eq!(reason, format!("not valid JSON: {}", parser_message(&json)));
    }
}

/// Of two problems, the one found first in this order is given: the top
/// members, `apps`, then each app (id, name, its text members, `serve`,
/// kind, strategy, folder, subdir), then the case pairs and the sites.
#[test]
fn the_first_problem_in_order_is_given() {
    let cases = [
        (
            r#"{"default_type":3}"#.to_string(),
            "default_type is not text",
        ),
        (
            manifest_of(&[r#"{"id":"a b"}"#]),
            r#"app "a b": id cannot name a folder and a web address"#,
        ),
        (
            manifest_of(&[r#"{"id":"a","name":"A","type":3,"serve":"x"}"#]),
            r#"app "a": type is not text"#,
        ),
        (
            manifest_of(&[
                r#"{"id":"a","name":"A","runtime_strategy":"system","serve":{"kind":"wasm","subdir":"x/y"}}"#,
            ]),
            r#"app "a": serve.kind "wasm" is not shinylive, container or native"#,
        ),
        (
            manifest_of(&[r#"{"id":"a","name":"A","path":"/abs"}"#]),
            r#"app "a": kind "native" does not fit runtime_strategy none"#,
        ),
        (
            manifest_of(&[
                r#"{"id":"a","name":"A","runtime_strategy":"system","path":"/abs","serve":{"subdir":"x/y"}}"#,
            ]),
            r#"app "a": path "/abs" does not name a folder under resources"#,
        ),
        (
            manifest_of(&[LIVE, r#"{"id":"A","runtime_strategy":"shinylive"}"#]),
            r#"app "A" has no text name"#,
        ),
        (
            manifest_of(&[
                LIVE,
                r#"{"id":"A","name":"B","runtime_strategy":"shinylive","serve":{"site":"src/two"}}"#,
            ]),
            r#"apps "a" and "A" have ids equal ignoring case"#,
        ),
    ];
    for (json, reason) in &cases {
        assert_eq!(parse(json).unwrap_err(), *reason, "{json}");
    }
}

#[test]
fn a_refusal_names_the_file() {
    assert_eq!(
        refusal_text("app 1 has no text id"),
        "apps-manifest.json: app 1 has no text id"
    );
}

#[test]
fn ids_follow_the_id_rule() {
    let long = "x".repeat(64);
    for id in [
        "a",
        "dashboard",
        "data-explorer",
        "A_1",
        "9lives",
        long.as_str(),
        "com0",
        "COM10",
        "lpt10",
        "console",
    ] {
        assert_eq!(app_id_problem(id), None, "{id}");
    }

    let too_long = "x".repeat(65);
    for id in [
        "dash board",
        "dash.board",
        "-dash",
        "_dash",
        "data/explorer",
        too_long.as_str(),
        "\u{e9}",
        "\u{212a}",
        "",
    ] {
        assert_eq!(
            app_id_problem(id),
            Some("cannot name a folder and a web address"),
            "{id:?}"
        );
    }
    for id in ["shinylive", "ShinyLive"] {
        assert_eq!(
            app_id_problem(id),
            Some("is reserved for the files every shinylive app shares"),
            "{id}"
        );
    }
    for id in ["con", "Nul", "AUX", "PRN", "COM1", "lpt9"] {
        assert_eq!(
            app_id_problem(id),
            Some("is a reserved file name on Windows"),
            "{id}"
        );
    }
}

#[test]
fn kind_strategy_and_type_fall_back_in_order() {
    let manifest = reads(
        r#"{"schema_version":"2","default_type":"py-shiny","runtime_strategy":"bundled","apps":[
                {"id":"live","name":"L","runtime_strategy":"shinylive"},
                {"id":"box","name":"B","runtime_strategy":"container","path":"src/apps/box"},
                {"id":"py","name":"P","path":"src/apps/py"},
                {"id":"own","name":"O","type":"r-shiny","runtime_strategy":"system",
                 "serve":{"path":"src/apps/own","runtime_strategy":"auto-download"}}
            ]}"#,
    );
    let [live, boxed, py, own] = &manifest.apps[..] else {
        panic!("four apps: {:?}", manifest.apps);
    };
    assert_eq!(
        live.serve,
        Serve::Shinylive {
            subdir: "live".to_string()
        }
    );
    assert_eq!(live.backend_kind(), BackendKind::Shinylive);
    assert_eq!(
        boxed.serve,
        Serve::Container {
            folder: under_res(&["apps", "box"])
        }
    );
    assert_eq!(boxed.backend_kind(), BackendKind::Container);
    assert_eq!(
        py.serve,
        Serve::Native {
            folder: under_res(&["apps", "py"])
        }
    );
    assert_eq!(py.strategy, "bundled");
    assert_eq!(py.app_type, "py-shiny");
    assert_eq!(py.backend_kind(), BackendKind::NativePy);
    assert_eq!(own.strategy, "auto-download");
    assert_eq!(own.app_type, "r-shiny");
    assert_eq!(own.backend_kind(), BackendKind::NativeR);

    let manifest = reads(&manifest_of(&[
        r#"{"id":"r","name":"R","runtime_strategy":"system","path":"src/apps/r"}"#,
    ]));
    assert_eq!(manifest.apps[0].app_type, "r-shiny");
    assert_eq!(manifest.apps[0].backend_kind(), BackendKind::NativeR);
}

#[test]
fn a_shinylive_app_reads_site_and_subdir_only() {
    let manifest = reads(&manifest_of(&[
        r#"{"id":"a","name":"A","runtime_strategy":"shinylive","path":"/abs","serve":{"kind":"shinylive","path":"../x"}}"#,
    ]));
    assert_eq!(
        manifest.apps[0].serve,
        Serve::Shinylive {
            subdir: "a".to_string()
        }
    );
    assert_eq!(manifest.site, Some(under_res(&["shinylive-site"])));
}

#[test]
fn unknown_members_are_ignored() {
    let manifest = reads(
        r#"{"schema_version":"2","written_by":{"tool":"x"},"apps":[
                {"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":"shinylive","extra":[1]}}
            ]}"#,
    );
    assert_eq!(manifest.apps.len(), 1);
    assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
}

#[test]
fn a_missing_schema_version_warns_and_reads() {
    for top in ["", r#""schema_version":"","#, r#""schema_version":null,"#] {
        let manifest = reads(&format!(r#"{{{top}"apps":[{LIVE}]}}"#));
        assert_eq!(
            manifest.warnings,
            [r#"res/apps-manifest.json has no schema version (expected "2"); reading it anyway"#],
            "{top}"
        );
        assert_eq!(manifest.apps.len(), 1);
    }
}

#[test]
fn a_one_app_manifest_reads() {
    let manifest = reads(
        r#"{"schema_version":"2","apps":[{"id":"a","name":"A","runtime_strategy":"shinylive"}]}"#,
    );
    assert_eq!(manifest.apps.len(), 1);
    assert_eq!(manifest.site, Some(under_res(&["shinylive-site"])));
    assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
    assert_eq!(manifest.get("a").map(|app| app.name.as_str()), Some("A"));
    assert_eq!(manifest.get("A"), None);
}

#[test]
fn optional_members_may_be_null_or_missing() {
    let manifest = reads(
        r#"{"schema_version":"2","default_type":null,"runtime_strategy":"system","apps":[
                {"id":"a","name":"A","description":null,"icon":null,"serve":null,"type":null,
                 "runtime_strategy":null,"path":"src/apps/a"},
                {"id":"b","name":"B","serve":null,"type":null,"runtime_strategy":"shinylive"}
            ]}"#,
    );
    assert_eq!(
        manifest.apps[0].serve,
        Serve::Native {
            folder: under_res(&["apps", "a"])
        }
    );
    assert_eq!(manifest.apps[0].strategy, "system");
    assert_eq!(manifest.apps[0].app_type, "r-shiny");
    assert_eq!(
        manifest.apps[1].serve,
        Serve::Shinylive {
            subdir: "b".to_string()
        }
    );
    assert_eq!(manifest.apps[1].app_type, "r-shiny");
    assert_eq!(manifest.site, Some(under_res(&["shinylive-site"])));
}

#[test]
fn a_numeric_schema_version_warns_and_reads() {
    let manifest = reads(&format!(r#"{{"schema_version":2,"apps":[{LIVE}]}}"#));
    assert_eq!(
        manifest.warnings,
        [r#"res/apps-manifest.json has schema version 2, expected "2"; reading it anyway"#]
    );
    let manifest = reads(&format!(r#"{{"schema_version":"1","apps":[{LIVE}]}}"#));
    assert_eq!(
        manifest.warnings,
        [r#"res/apps-manifest.json has schema version "1", expected "2"; reading it anyway"#]
    );
}

#[test]
fn members_of_the_wrong_type_are_refused() {
    let cases = [
        (
            manifest_of(&[
                r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":3}}"#,
            ]),
            r#"app "a": serve.kind is not text"#,
        ),
        (
            manifest_of(&[r#"{"id":"a","name":["a"],"runtime_strategy":"shinylive"}"#]),
            r#"app "a" has no text name"#,
        ),
        (
            manifest_of(&[r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":"x"}"#]),
            r#"app "a": serve is not an object"#,
        ),
        (
            manifest_of(&[r#"{"id":7,"name":"A","runtime_strategy":"shinylive"}"#]),
            "app 1 has no text id",
        ),
        (
            format!(r#"{{"schema_version":"2","default_type":true,"apps":[{LIVE}]}}"#),
            "default_type is not text",
        ),
    ];
    for (json, reason) in &cases {
        assert_eq!(parse(json).unwrap_err(), *reason, "{json}");
    }
}

#[test]
fn no_file_is_no_suite() {
    let resources = tempfile::tempdir().unwrap();
    assert_eq!(read_apps_manifest(resources.path()), Ok(None));
}

#[test]
fn a_file_that_cannot_be_read_is_refused() {
    let resources = tempfile::tempdir().unwrap();
    fs::create_dir(resources.path().join(APPS_MANIFEST_FILE)).unwrap();
    let reason = read_apps_manifest(resources.path()).unwrap_err();
    assert!(reason.starts_with("cannot be read: "), "{reason}");
}
