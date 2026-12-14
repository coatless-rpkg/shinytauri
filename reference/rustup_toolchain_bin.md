# The bin directory of a toolchain that a rustup has installed

Asks `rustup which cargo` with `RUSTUP_AUTO_INSTALL=0`, so a missing
toolchain is reported rather than downloaded.

## Usage

``` r
rustup_toolchain_bin(rustup, toolchain)
```

## Arguments

- rustup:

  Character string. Path to `rustup`.

- toolchain:

  Character string. A toolchain name such as `"1.100.1"` or
  `"stable-aarch64-apple-darwin"`.

## Value

Character string. The directory that holds the toolchain's `cargo`, or
`NULL` when rustup does not have the toolchain.
