# Find the Tauri CLI in a directory

A prebuilt archive puts `cargo-tauri` at the top; `cargo install --root`
puts it in `bin`.

## Usage

``` r
tauri_cli_in_dir(dir)
```

## Arguments

- dir:

  Character string. A directory.

## Value

The path of the first of `<dir>/cargo-tauri` and `<dir>/bin/cargo-tauri`
(with `.exe` on Windows) that exists, or `NULL`.
