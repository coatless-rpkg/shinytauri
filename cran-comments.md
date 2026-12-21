This is a new submission. shinytauri wraps Shiny apps in desktop apps built with
Tauri. It is a sibling of my CRAN package shinyelectron, which uses Electron.

## R CMD check results

0 errors | 0 warnings | 1 note

* New submission.

The installed package is 6.5 MB. The articles take 2.9 MB with their figures
embedded, and the Rust source of the desktop shell takes 1.5 MB.

## Rust

* The package has no compiled code, and nothing is compiled or downloaded when
  it is installed or loaded.
* `inst/tauri/wrapper` holds the Rust source of the desktop shell. `export()`
  and `build_tauri_app()` copy it to the folder the user names and compile it
  there with the user's own Rust, only when the user calls them.
* No Rust crate is in the package. Cargo downloads them when a user builds an
  app, in the versions that `Cargo.lock` names. The package's own Rust source is
  by the package author.

## Downloads

Files are downloaded only when a user calls a function that needs them, over
https: `install_rust()`, `install_tauri_cli()`, `install_r_portable()` and
`install_python_standalone()`, and the builds that need the same files. They go
to the user's cache folder, which `cache_info()` lists and `cache_clear()`
empties.

Three other tools keep their downloads in their own cache folders when a user
exports an app: the shinylive package its assets, with the default strategy;
Cargo the crates; and Tauri the tools that make the installers.

## Examples and tests

They need no network, Rust, Python, Docker or Podman. Examples that would start
such a tool, download or build run only in interactive sessions. Tests that need
the network or open a local port are skipped on CRAN.

## Test environments

* local: macOS 27.3 on Apple silicon, R 4.6.2, with `--as-cran`
* GitHub Actions: macOS, Windows and Ubuntu with R release, and Ubuntu with
  R devel and R oldrel-1

## Reverse dependencies

This is a new package, so there are none.
