# Ask a Rust toolchain for its versions and installed targets

Runs `rustc` and `cargo` from the toolchain's `bin_dir` directly, never
from `PATH`, in the environment from
[`rust_subprocess_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_subprocess_env.md),
which turns off rustup's auto-install: a rustup proxy whose toolchain is
missing fails instead of downloading it. Starts no process when
`bin_dir` is `NULL`.

## Usage

``` r
rust_toolchain_probe(rust)
```

## Arguments

- rust:

  A toolchain from
  [`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md).

## Value

`list(rustc, cargo, targets)`: `rustc` and `cargo` are the versions from
`--version`, or `NULL` when the tool fails or prints none; `targets` is
[`rust_installed_targets()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_installed_targets.md)
of `rustc --print sysroot`, or `character(0)` when that fails.
