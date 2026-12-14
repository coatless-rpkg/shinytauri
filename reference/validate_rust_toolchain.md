# Check the Rust toolchain a build would use

Finds the toolchain with
[`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md),
asks it for its versions and targets with
[`rust_toolchain_probe()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain_probe.md),
and aborts with the fix when it cannot build.

## Usage

``` r
validate_rust_toolchain(targets = NULL, config = list())
```

## Arguments

- targets:

  Character vector. Rust target triples for this platform, such as
  [`rust_target_triple()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_target_triple.md)
  returns, or `NULL` for this machine's.

- config:

  List. The app's configuration; `config$rust$version` selects the
  toolchain.

## Value

Invisibly,
`list(source, toolchain, version, cargo_version, targets, bin_dir)`:
`source`, `toolchain` and `bin_dir` from
[`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md),
`version` and `cargo_version` from `rustc --version` and
`cargo --version`, and `targets`, the targets the toolchain has
installed. Aborts with class `shinytauri_rust_not_found`,
`shinytauri_rust_too_old` or `shinytauri_rust_target_missing`.

## Details

Checks, in order, that the Rust:

1.  is found;

2.  is installed in the rustup that was found;

3.  answers `rustc --version` and `cargo --version`;

4.  is the version `rust.version` asks for, when that is a number and
    the Rust was found on `PATH` (see
    [`rust_version_differs()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_version_differs.md));
    a rustup selects the version by name;

5.  is `RUST_MIN_VERSION` or newer (a version that cannot be read
    passes);

6.  has every target in `targets` installed.

With `rust.version` set, a fix that installs Rust passes it as
`install_rust(version =)`:
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
alone installs the pin, which a set `rust.version` would not select.
