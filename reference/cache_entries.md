# List the entries in the cache

Reads the layouts that
[`cache_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_dir.md)
describes and skips every other folder in them, such as rustup's
`downloads/`, a musl toolchain, the `<version>.staging-<pid>` folder of
a Tauri CLI install that did not finish, or a `release/` folder in place
of a target triple. On Windows it also reads the Cargo build caches in
[`windows_target_root()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/windows_target_root.md).

## Usage

``` r
cache_entries(dir)
```

## Arguments

- dir:

  Character string. The cache directory; it need not exist.

## Value

A data frame with one row per entry and the columns `runtime`,
`version`, `platform`, `arch` and `path`.
