# The SHA-256 that GitHub publishes for a Tauri CLI release asset

The SHA-256 that GitHub publishes for a Tauri CLI release asset

## Usage

``` r
tauri_cli_published_sha256(version, asset)
```

## Arguments

- version:

  Character string. The Tauri CLI version.

- asset:

  Character string. The asset's file name, such as
  `"cargo-tauri-aarch64-apple-darwin.zip"`.

## Value

Character string. The hex digest of `asset` in the
`tauri-cli-v<version>` release, without its `sha256:` prefix. `NULL`
when the release or asset has no digest, or the request fails.
