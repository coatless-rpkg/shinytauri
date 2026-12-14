# Stop the build when the cached runtime holds dead links

The copy into the app follows every link, and a dead one makes it fail.
Portable R for macOS links its fontconfig files into CRAN's
`R.framework`, so on a Mac without CRAN's R those links are dead.

## Usage

``` r
check_runtime_links(runtime_dir, language, platform)
```

## Arguments

- runtime_dir:

  Character. The cached runtime, from
  [`cached_runtime_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cached_runtime_dir.md).

- language:

  Character. `"r"` or `"python"`.

- platform:

  Character. The target platform.

## Value

`TRUE`, invisibly, when no link is dead. Otherwise stops with class
`shinytauri_dead_runtime_link`, naming at most 10 links and their
targets.
