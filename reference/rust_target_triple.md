# Rust target triples for a platform and its architectures

Rust target triples for a platform and its architectures

## Usage

``` r
rust_target_triple(
  platform = detect_current_platform(),
  arch = detect_current_arch()
)
```

## Arguments

- platform:

  Character string. `"mac"`, `"win"` or `"linux"`.

- arch:

  Character vector. `"x64"` or `"arm64"`.

## Value

Character vector, one triple per element of `arch`, such as
`"aarch64-apple-darwin"`. Aborts with class
`shinytauri_unsupported_target` for any other platform or architecture.
