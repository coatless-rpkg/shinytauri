# Split a rustup toolchain name into its channel and host

Split a rustup toolchain name into its channel and host

## Usage

``` r
split_toolchain_name(name)
```

## Arguments

- name:

  Character string. A toolchain name such as
  `"1.100.1-aarch64-apple-darwin"`, `"stable-x86_64-pc-windows-msvc"` or
  a bare triple.

## Value

`list(channel, platform, arch)`, with `channel` `NULL` for a bare
triple, or `NULL` when `name` does not end in one of the triples that
[`rust_target_triple()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_target_triple.md)
returns.
