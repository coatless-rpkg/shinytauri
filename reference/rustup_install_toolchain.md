# Install a toolchain and its targets with a rustup

`rustup toolchain install` runs with `--no-self-update`, so it never
replaces `rustup` itself: the cached rustup stays the release whose
checksum
[`download_rustup_init()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/download_rustup_init.md)
checked, and a system rustup stays the release its owner installed.

## Usage

``` r
rustup_install_toolchain(rustup, version, targets, env = NULL, verbose = TRUE)
```

## Arguments

- rustup:

  Character string. Path to `rustup`.

- version:

  Character string. The toolchain, such as `"1.100.1"`.

- targets:

  Character vector. Target triples to add; may be empty.

- env:

  Named character vector or `NULL`. The environment to run `rustup` in;
  see
  [`run_toolchain_install()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_toolchain_install.md).

- verbose:

  Logical. Whether to show rustup's output as it runs.

## Value

`NULL`, invisibly. Aborts with class `shinytauri_rust_install_failed`
when `rustup` exits with a non-zero status.
