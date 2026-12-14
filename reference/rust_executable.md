# Find a tool in a Rust toolchain

Find a tool in a Rust toolchain

## Usage

``` r
rust_executable(name, rust = rust_toolchain())
```

## Arguments

- name:

  Character string. The tool's name without an extension, such as
  `"cargo"`.

- rust:

  A toolchain from
  [`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md),
  or `NULL`.

## Value

The path `<bin_dir>/<name>` (with `.exe` on Windows) when that file
exists, otherwise `NULL`. Also `NULL` when `rust` or its `bin_dir` is
`NULL`.
