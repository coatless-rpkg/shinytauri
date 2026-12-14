# Get or create the cache directory path

Returns the path where shinytauri stores downloaded runtimes and
toolchains (R, Python, Rust, the Tauri CLI) and Cargo's build cache. By
default, the directory is created if it doesn't already exist. Pass
`create = FALSE` to query the path without side effects.

## Usage

``` r
cache_dir(create = TRUE)
```

## Arguments

- create:

  Logical. Whether to create the directory if it doesn't exist. Default
  is TRUE.

## Value

Character string. Absolute path to the cache directory, typically
`~/.cache/shinytauri/assets` on Linux,
`~/Library/Caches/shinytauri/assets` on macOS, or
`%LOCALAPPDATA%/shinytauri/shinytauri/Cache/assets` on Windows.

## Cache Layout

Each kind of cached asset has its own folder:

    assets/
    |-- r/<platform>/<arch>/<version>/
    |-- python/<platform>/<arch>/<version>/
    |-- rust/rustup/ and rust/cargo/            RUSTUP_HOME and CARGO_HOME of install_rust()
    |-- tauri-cli/<platform>/<arch>/<version>/
    |-- cargo-target/<tauri-version>/<target-triple>/target/   (macOS and Linux)
    %LOCALAPPDATA%/shinytauri/ct/<tauri-version>/target/<target-triple>/   (Windows)

On Windows, Cargo's build cache is outside the cache directory, where
its paths are shorter: with Windows' long paths off, every path must
stay under 260 characters.
[`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md),
[`cache_remove()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_remove.md)
and
[`cache_clear()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_clear.md)
treat it as part of the cache.

Use
[`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
to see what's actually installed with disk usage.

## See also

[`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
to see what's cached,
[`cache_clear()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_clear.md)
to remove cached assets,
[`cache_remove()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_remove.md)
to remove a specific version.

## Examples

``` r
# Query the cache path without creating it
cache_dir(create = FALSE)
#> [1] "/home/runner/.cache/shinytauri/assets"

# Get or create the cache directory (writes to the user cache dir)
if (interactive()) {
  cache_dir()
}
```
