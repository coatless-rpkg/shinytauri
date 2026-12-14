# The Tauri version a generated Cargo.toml asks for

Reads the exact version from the `tauri = { version = "=..." }` line
that
[`write_cargo_toml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_cargo_toml.md)
writes.

## Usage

``` r
cargo_toml_tauri_version(path)
```

## Arguments

- path:

  Character. The path of `src-tauri/Cargo.toml`.

## Value

The version, such as `"2.13.0"`, or `NULL` when the file has no such
line or cannot be read.
