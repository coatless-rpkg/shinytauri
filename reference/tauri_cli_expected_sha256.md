# The SHA-256 a prebuilt Tauri CLI archive must have

The SHA-256 a prebuilt Tauri CLI archive must have

## Usage

``` r
tauri_cli_expected_sha256(version, triple)
```

## Arguments

- version:

  Character string. The Tauri CLI version.

- triple:

  Character string. The Rust target triple of the host.

## Value

Character string. For the Tauri CLI shinytauri pins, the hash pinned for
`triple`, with no request; for another version, the digest GitHub
publishes, from
[`tauri_cli_published_sha256()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_published_sha256.md).
`NULL` when there is none.
