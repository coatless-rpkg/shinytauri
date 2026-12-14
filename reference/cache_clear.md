# Clear the asset cache

Removes cached runtimes, toolchains and build caches from the cache
directory.

## Usage

``` r
cache_clear(
  what = c("all", "r", "python", "rust", "tauri-cli", "cargo-target")
)
```

## Arguments

- what:

  Character string specifying what to clear. One of `"all"`, `"r"`,
  `"python"`, `"rust"`, `"tauri-cli"` or `"cargo-target"`.

## Value

Invisibly returns NULL.

## Details

Use this function to free disk space or force re-downloading of assets:

- `"r"`: Removes only cached R installations

- `"python"`: Removes only cached Python installations

- `"rust"`: Removes the Rust that
  [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
  put in the cache: its rustup, its toolchains and the crates Cargo
  downloaded for them. A system rustup is not touched.

- `"tauri-cli"`: Removes only cached Tauri CLIs

- `"cargo-target"`: Removes Cargo's build cache, so the next build of
  each app compiles Tauri and its dependencies again. On Windows that
  includes `%LOCALAPPDATA%/shinytauri/ct`, outside the cache directory.

- `"all"`: Removes all cached assets

If neither the cache directory nor, on Windows, the build cache outside
it exists, a message is shown and nothing is done.

## Examples

``` r
if (FALSE) { # interactive()
# Clear everything in the cache
cache_clear()

# Clear only R installations
cache_clear("r")

# Clear only Python installations
cache_clear("python")

# Clear only the Rust that install_rust() put in the cache
cache_clear("rust")

# Clear only Tauri CLIs
cache_clear("tauri-cli")

# Clear only Cargo's build cache
cache_clear("cargo-target")
}
```
