# Remove a specific cached runtime version

Removes a single cached runtime version instead of clearing the entire
cache. Use
[`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
to see what's available.

## Usage

``` r
cache_remove(
  runtime = c("r", "python", "rust", "tauri-cli", "cargo-target"),
  version,
  platform = NULL,
  arch = NULL
)
```

## Arguments

- runtime:

  Character string. One of `"r"`, `"python"`, `"rust"`, `"tauri-cli"` or
  `"cargo-target"`.

- version:

  Character string. Version to remove, as
  [`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
  reports it (e.g., `"4.5.3"`, `"3.14.6"`, `"1.100.1"`, `"2.13.0"`): the
  channel for `"rust"`, the Tauri version for `"cargo-target"`. An empty
  string or a path such as `".."` is an error, not a wider removal.

- platform:

  Character string. Platform (`"win"`, `"mac"`, or `"linux"`). Required
  for all runtimes. Use the same canonical names that
  [`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
  reports in the `platform` column.

- arch:

  Character string. Architecture (`"x64"` or `"arm64"`). Required for
  all runtimes.

## Value

Invisibly returns TRUE if removed, FALSE if not found.

## Details

`"rust"` removes a toolchain from the cache's own rustup, together with
rustup's update hash for it; a system rustup is never touched.
`"cargo-target"` removes the build cache of one Tauri version for one
target, and the next build of an app for that target compiles Tauri
again. On Windows, the build scripts and macros that every target shares
stay until `cache_clear("cargo-target")`.

## See also

[`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
to list cached versions,
[`cache_clear()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_clear.md)
to remove all cached assets of a type.

## Examples

``` r
if (FALSE) { # interactive()
# Remove a specific R version
cache_remove("r", "4.4.0", "mac", "arm64")

# Remove a cached Python version
cache_remove("python", "3.14.6", "win", "x64")

# Remove a Rust toolchain that install_rust() put in the cache
cache_remove("rust", "1.100.1", "mac", "arm64")

# Remove a cached Tauri CLI version
cache_remove("tauri-cli", "2.13.0", "linux", "x64")

# Remove the Windows x64 build cache of Tauri 2.13.0 apps
cache_remove("cargo-target", "2.13.0", "win", "x64")
}
```
