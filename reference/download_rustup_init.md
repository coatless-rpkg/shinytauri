# Download rustup-init and check it against its published checksum

Fetches the SHA-256 published beside rustup-init first, and downloads
nothing when that fails. A download whose hash differs, or cannot be
computed, is deleted.

## Usage

``` r
download_rustup_init(host, dest_dir, verbose = TRUE)
```

## Arguments

- host:

  Character string. The Rust target triple of this machine.

- dest_dir:

  Character string. An existing directory to download into.

- verbose:

  Logical. Whether to show progress messages.

## Value

The path to `<dest_dir>/rustup-init` (`rustup-init.exe` on Windows),
executable except on Windows. Aborts with class
`shinytauri_checksum_unavailable`, `shinytauri_download_failed` or
`shinytauri_checksum_mismatch`.
