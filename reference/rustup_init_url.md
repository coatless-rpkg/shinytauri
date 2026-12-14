# The download URL of a pinned rustup-init

The download URL of a pinned rustup-init

## Usage

``` r
rustup_init_url(
  host,
  rustup_version = SHINYTAURI_DEFAULTS$tauri_toolchain$rustup
)
```

## Arguments

- host:

  Character string. The Rust target triple of this machine, such as
  `"aarch64-apple-darwin"`.

- rustup_version:

  Character string. The rustup release.

## Value

Character string.
`https://static.rust-lang.org/rustup/archive/<rustup_version>/<host>/rustup-init`,
with `.exe` for a Windows host.
