# Stop an R app that would need portable R on Linux

The `"bundled"` and `"auto-download"` strategies give an R app a
portable R, which has no Linux build.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
checks this on every export, built or not, before the app files are
prepared;
[`check_build_strategy()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_build_strategy.md)
checks it again for direct callers of
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md).

## Usage

``` r
check_r_runtime_platform(
  app_type,
  runtime_strategy,
  platform,
  call = rlang::caller_env()
)
```

## Arguments

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- runtime_strategy:

  Character. The runtime strategy.

- platform:

  Character vector. The target platforms.

- call:

  Environment. The call to name in the error.

## Value

`TRUE`, invisibly, when no target needs portable R on Linux. Otherwise
stops with class `shinytauri_r_runtime_unsupported`.
