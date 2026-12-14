# Install the Tauri CLI

Installs `cargo-tauri`, the command-line tool that builds Tauri apps,
into the shinytauri cache: the version shinytauri pins, or another Tauri
2 version. It needs no admin rights, and it does not change `PATH`.

## Usage

``` r
install_tauri_cli(
  version = NULL,
  method = c("auto", "binary", "cargo"),
  force = FALSE,
  verbose = TRUE
)
```

## Arguments

- version:

  Character string or `NULL`. The Tauri CLI to install: `NULL` for the
  version shinytauri pins, 2.13.0, or another Tauri 2 version such as
  `"2.12.6"`.

- method:

  Character string. How to install it:

  - `"auto"` (default): download the prebuilt CLI, and build it with
    cargo instead when the prebuilt one cannot be downloaded, has no
    published checksum, or does not run on this machine. A download
    whose checksum does not match stops the install.

  - `"binary"`: only download the prebuilt CLI.

  - `"cargo"`: only build it from source with `cargo install`, which
    needs Rust (see
    [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md))
    and takes several minutes.

- force:

  Logical. Whether to install again even when that version is already
  cached. Default is `FALSE`.

- verbose:

  Logical. Whether to print progress messages. Default is `TRUE`.

## Value

Invisibly, the path to the installed `cargo-tauri`.

## Details

A prebuilt CLI is installed only after its archive matches its SHA-256
checksum: for the pinned version the checksum ships with shinytauri, and
for another version it is the digest GitHub publishes for the release
asset. The new CLI must run and report its version before it replaces
one already in the cache, so a failed reinstall leaves the old CLI
working.

## See also

[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)

## Examples

``` r
if (FALSE) { # interactive()
# Install the pinned Tauri CLI
install_tauri_cli()

# Build it from source with cargo instead
install_tauri_cli(method = "cargo")
}
```
