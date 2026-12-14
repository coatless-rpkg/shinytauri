# The download URL of a prebuilt Tauri CLI

The download URL of a prebuilt Tauri CLI

## Usage

``` r
tauri_cli_download_url(version, triple)
```

## Arguments

- version:

  Character string. The Tauri CLI version, such as `"2.13.0"`.

- triple:

  Character string. The Rust target triple of the host, such as
  `"aarch64-apple-darwin"`.

## Value

Character string. The `cargo-tauri-<triple>` asset of the
`tauri-cli-v<version>` GitHub release: a `.zip` for macOS and Windows, a
`.tgz` for Linux.
