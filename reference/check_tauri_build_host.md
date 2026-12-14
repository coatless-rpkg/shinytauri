# Stop when a target is another system than this one

Tauri builds apps only for the system it runs on: it cannot
cross-compile.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
checks this before anything is converted, and
[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
reports it.

## Usage

``` r
check_tauri_build_host(
  platform,
  from_config = character(0),
  call = rlang::caller_env()
)
```

## Arguments

- platform:

  Character vector. The target platforms.

- from_config:

  Character vector. The settings that supplied the targets, from
  [`resolve_build_targets()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_build_targets.md).

- call:

  Environment. The call to name in the error.

## Value

`TRUE`, invisibly, when every target is this system. Otherwise stops
with class `shinytauri_cross_build`.
