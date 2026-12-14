# Find the Rust toolchain to build with

Looks in the shinytauri cache, then in a system rustup, then on `PATH`.

## Usage

``` r
rust_toolchain(version = NULL)
```

## Arguments

- version:

  Character string or `NULL`. The toolchain `rust.version` asks for;
  `NULL` accepts any Rust, preferring the pin.

## Value

`NULL` when no Rust is found. Otherwise
`list(source, toolchain, bin_dir, rustup, rustup_home, cargo_home)`:
`source` is `"managed"`, `"rustup"` or `"path"`; `toolchain` is `NULL`
for `"path"` and for a rustup with no default; `bin_dir` is `NULL` when
the rustup lacks the toolchain; `rustup_home` and `cargo_home` are set
only for `"managed"`.

## Details

Takes the first of:

1.  `<version or pin>-<host>` in the shinytauri cache.

2.  With `version` unset, the newest toolchain in the cache (numbered
    channels first, then others such as `stable`).

3.  With `version` set, that toolchain in a system rustup.

4.  With `version` set and a rustup in the cache, that toolchain,
    reported as not installed against the cache.

5.  With `version` set and a system rustup, that toolchain, reported as
    not installed against the system rustup.

6.  With `version` unset, the pin, or else the default toolchain, in a
    system rustup.

7.  `cargo` and `rustc` on `PATH`, unless that `cargo` is a proxy of the
    system rustup from step 6 (see
    [`is_rustup_proxy()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/is_rustup_proxy.md)).

8.  With `version` unset, a system rustup that has neither the pin nor
    its default, reported with its default (possibly `NULL`) as not
    installed.

Steps 4 and 5 report a configured toolchain that is missing as not
installed, with the rustup that `install_rust(version = ...)` would use.
Step 7 skips the rustup's own proxies because step 6 has already found
their toolchain missing: running one would report nothing useful, and
rustup 1.28.1 and later would download the toolchain to run it.
