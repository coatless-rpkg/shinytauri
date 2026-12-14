# Install the Rust toolchain

Installs a Rust toolchain for building Tauri apps, with the targets for
the architectures you build for: the Rust version shinytauri pins, or
another one. It needs no admin rights, and it does not change `PATH` or
your shell profile.

## Usage

``` r
install_rust(
  version = NULL,
  arch = NULL,
  force = FALSE,
  use_system_rustup = TRUE,
  verbose = TRUE
)
```

## Arguments

- version:

  Character string or `NULL`. The Rust toolchain to install: `NULL` for
  the version shinytauri pins, a version such as `"1.100.1"`, or
  `"stable"`.

- arch:

  Character vector or `NULL`. Architectures to build for, `"x64"` or
  `"arm64"`; their Rust targets for this operating system are added.
  `NULL` is this machine's architecture.

- force:

  Logical. Whether to delete the Rust that shinytauri cached, and only
  that, then install again. Default is `FALSE`.

- use_system_rustup:

  Logical. Whether to use a rustup already on this machine, which
  installs into its own `~/.rustup`. `FALSE` installs rustup into the
  shinytauri cache instead. Default is `TRUE`.

- verbose:

  Logical. Whether to print progress messages. Default is `TRUE`.

## Value

Invisibly, the path to the toolchain's `bin` directory, which holds
`cargo` and `rustc`.

## Details

Takes the first of these that applies:

1.  The toolchain and its targets are already in the shinytauri cache:
    it installs nothing.

2.  The shinytauri cache has its own rustup: that rustup installs the
    toolchain and its targets into the cache.

3.  `use_system_rustup` is `TRUE` and this machine has a rustup: that
    rustup installs them, into its own `~/.rustup`.

4.  Otherwise it downloads `rustup-init`, the rustup release shinytauri
    pins, checks it against the SHA-256 checksum published beside it,
    and runs it to install rustup and the toolchain into the shinytauri
    cache.

On Windows, Rust links programs with the Microsoft C++ Build Tools, so
`install_rust()` stops before it downloads anything when they are
missing.

## See also

[`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md),
[`install_r_portable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_r_portable.md)

## Examples

``` r
if (FALSE) { # interactive()
# Install the pinned Rust for this machine
install_rust()

# Add the Intel target too, for a universal macOS build
install_rust(arch = c("arm64", "x64"))

# Install rustup into the shinytauri cache even when one is installed
install_rust(use_system_rustup = FALSE)
}
```
