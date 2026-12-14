# Download a prebuilt Tauri CLI and check it

Looks up the expected SHA-256 first, and downloads nothing without one.
The archive is checked, then extracted into
`<install_path>.staging-<pid>`, which is removed on exit, and handed to
[`install_staged_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_staged_tauri_cli.md).

## Usage

``` r
download_tauri_cli_binary(version, triple, install_path, verbose = TRUE)
```

## Arguments

- version:

  Character string. The Tauri CLI version.

- triple:

  Character string. The Rust target triple of the host.

- install_path:

  Character string. Where the CLI goes; see
  [`tauri_cli_install_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_install_path.md).

- verbose:

  Logical. Whether to show progress messages.

## Value

The path to `cargo-tauri` inside `install_path`. Aborts with class
`shinytauri_checksum_unavailable`, `shinytauri_download_failed`,
`shinytauri_checksum_mismatch`, `shinytauri_tauri_cli_broken` (also when
extracting the archive warns) or `shinytauri_tauri_cli_in_use`.
