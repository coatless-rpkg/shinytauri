# Where the Windows build caches are

`%LOCALAPPDATA%/shinytauri/ct`, beside the folder that holds the cache
rather than inside it, so cargo's paths stay short.
[`cargo_target_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cargo_target_dir.md),
[`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md),
[`cache_remove()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_remove.md)
and
[`cache_clear()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_clear.md)
all read it from here.

## Usage

``` r
windows_target_root()
```

## Value

The path on Windows, or `NULL` elsewhere and when `LOCALAPPDATA` is not
set; the build cache is then inside the cache.
