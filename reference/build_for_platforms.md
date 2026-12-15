# Build a prepared Tauri project for its targets

The tail that
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
and
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md)
share, run once the project holds its app files and
[`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md)
has run. It writes `src-tauri/Cargo.toml`
([`write_cargo_toml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_cargo_toml.md)),
`src-tauri/shinytauri-build.json`, which names the Rust version that
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
builds with again, `tauri.conf.json` with the bundles of
[`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md),
and the icons
([`write_tauri_icons()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_tauri_icons.md)).
Then it builds each target with
[`tauri_build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_build_bundles.md)
into `<output_dir>/dist`, or, for several architectures, into
`<output_dir>/dist/<Rust target>`, since the two Mac builds both make
`<productName>.app`. The copy of the resources that tauri-build leaves
in the shared target folder is deleted before and after each build
([`clear_resource_copy()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/clear_resource_copy.md)).

## Usage

``` r
build_for_platforms(
  output_dir,
  platform,
  arch,
  signing = NULL,
  config = NULL,
  verbose = TRUE,
  identity,
  cli,
  icon = NULL,
  update_env = NULL
)
```

## Arguments

- output_dir:

  Character. The Tauri project directory.

- platform:

  Character. The target platform. The callers have checked with
  [`check_tauri_build_host()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_tauri_build_host.md)
  that it is this system.

- arch:

  Character vector of target architectures.

- signing:

  List from
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md),
  or `NULL` for an unsigned build.

- config:

  List. The effective configuration, or `NULL`.

- verbose:

  Logical whether to show progress.

- identity:

  List. The app's identity, from
  [`tauri_identity()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_identity.md).

- cli:

  Character. Path to `cargo-tauri`, from
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md).

- icon:

  Character. Path to the app icon, or `NULL`.

- update_env:

  Named character vector. The key that signs the updates and its
  password, from
  [`resolve_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_updates.md),
  or `NULL` without updates.

## Value

The `dist` folder, invisibly. Stops with class
`shinytauri_build_failed`, whose parent is the error of the step that
failed.

## Details

A build that makes a Windows installer first checks that the installer
can open every file in `resources/`
([`check_windows_path_lengths()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_windows_path_lengths.md)).

A signed macOS build signs the programs and libraries in `resources/`
first
([`sign_macos_files()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sign_macos_files.md)),
and has each built app checked
([`check_macos_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_macos_app.md)).

With updates on, `dist` also gets the update files with their
signatures, and one `latest.json` for all the targets
([`write_latest_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_latest_json.md)).
