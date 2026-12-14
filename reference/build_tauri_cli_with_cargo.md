# Build a Tauri CLI from source with cargo

Runs `cargo install tauri-cli --version =<version> --locked` from the
Rust toolchain that
[`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md)
chooses, in its environment, into `<install_path>.staging-<pid>`, which
is removed on exit, and hands the result to
[`install_staged_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_staged_tauri_cli.md).

## Usage

``` r
build_tauri_cli_with_cargo(version, install_path, verbose = TRUE)
```

## Arguments

- version:

  Character string. The Tauri CLI version.

- install_path:

  Character string. Where the CLI goes; see
  [`tauri_cli_install_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_install_path.md).

- verbose:

  Logical. Whether to show progress messages and cargo's output.

## Value

The path to `cargo-tauri` inside `install_path`. Aborts with class
`shinytauri_rust_not_found` without Rust,
`shinytauri_tauri_cli_build_failed` when cargo fails,
`shinytauri_tauri_cli_broken` or `shinytauri_tauri_cli_in_use`.
