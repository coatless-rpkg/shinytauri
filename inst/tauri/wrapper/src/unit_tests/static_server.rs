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
