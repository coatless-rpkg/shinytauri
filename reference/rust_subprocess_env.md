# The environment to run a Rust toolchain's tools in

Makes the toolchain's tools, and the tools they start, run from that
toolchain: its `bin_dir` goes first on `PATH`, so an earlier `cargo` or
`rustc` on `PATH`, such as Homebrew's, cannot shadow it.

## Usage

``` r
rust_subprocess_env(rust = rust_toolchain(), target_dir = NULL)
```

## Arguments

- rust:

  A toolchain from
  [`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md),
  or `NULL`.

- target_dir:

  Character string or `NULL`. The directory for cargo's build output,
  such as
  [`cargo_target_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cargo_target_dir.md).

## Value

A named character vector for the `env` argument of
[`run_command_safe()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_command_safe.md),
or `NULL` when `rust` or its `bin_dir` is `NULL`.

## Details

After `"current"`, which keeps the rest of the session's environment,
sets:

1.  `RUSTUP_HOME` and `CARGO_HOME`, for a toolchain in the shinytauri
    cache;

2.  `RUSTUP_TOOLCHAIN`, for a toolchain that rustup manages, so a rustup
    proxy runs that toolchain; then `RUSTUP_AUTO_INSTALL = "0"` for
    every toolchain, so a rustup proxy whose toolchain is missing fails
    rather than downloading it. A Rust found on `PATH` gets it too: its
    `cargo` may be a proxy of a rustup that
    [`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md)
    cannot see, and a `cargo` that is not a rustup proxy ignores it;

3.  `PATH`, with `bin_dir` first (see
    [`path_with_first()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/path_with_first.md));

4.  `DYLD_FALLBACK_LIBRARY_PATH` on macOS, with the toolchain's `lib`
    first when it holds `libLLVM.dylib`. rustup's `rust-objcopy`, which
    removes the symbols from a release build, does not find that library
    itself, and the build then keeps them with only a warning;

5.  `CARGO_TARGET_DIR`, when `target_dir` is given.

Callers add their own variables with `c(env, KEY = value)`.
