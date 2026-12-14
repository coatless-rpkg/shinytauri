# The default toolchain of a rustup

rustup 1.29.3 names a default even when that toolchain is not installed,
so a name here does not mean it is installed.

## Usage

``` r
rustup_default_toolchain(rustup)
```

## Arguments

- rustup:

  Character string. Path to `rustup`.

## Value

Character string. The first word of `rustup default`, or `NULL` when it
fails.
