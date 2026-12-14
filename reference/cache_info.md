# Show cached runtime information

Lists everything in the cache (R and Python runtimes, Rust toolchains,
Tauri CLIs and Cargo build caches) with their versions, platforms,
architectures, and disk usage. Modeled after
[`shinylive::assets_info()`](https://posit-dev.github.io/r-shinylive/reference/assets.html).

## Usage

``` r
cache_info(quiet = FALSE)
```

## Arguments

- quiet:

  Logical. If TRUE, suppresses console output and returns the results
  invisibly. Default is FALSE.

## Value

A data frame (returned invisibly) with columns: `runtime` (character),
`version` (character), `platform` (character), `arch` (character),
`size` (character, human-readable), and `path` (character).

## Details

A Rust toolchain's `version` is its rustup channel, such as `"1.100.1"`
or `"stable"`; a Cargo build cache's `version` is the Tauri version of
the apps built into it. Folders outside the layouts that
[`cache_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_dir.md)
describes are not listed: rustup's own folders, toolchains for other
targets, a Tauri CLI install that did not finish.

On Windows the Cargo build caches are outside the cache directory (see
[`cache_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_dir.md));
they are listed, and counted in the total, all the same.

Sizing a Cargo build cache walks tens of thousands of files and can take
seconds.

## See also

[`cache_clear()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_clear.md)
to remove cached assets,
[`cache_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_dir.md)
for the cache location.

## Examples

``` r
# Programmatic access (safe to run -- just inspects the cache dir)
df <- cache_info(quiet = TRUE)
nrow(df)  # number of cached runtimes
#> [1] 0

# Pretty-print the cache contents
cache_info()
#> ℹ No cached assets found
```
