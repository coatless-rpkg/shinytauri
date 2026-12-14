# The identity Tauri gives an app

The values both
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
and
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md)
hand to the project, computed once and checked before anything is
written: the Tauri version from
[`resolve_tauri_build_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_tauri_build_version.md),
the slug (`app.slug`, else the slug of `app_name`), and the identifier,
version and product name that
[`tauri_identifier()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_identifier.md),
[`tauri_app_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_app_version.md)
and
[`tauri_product_name()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_product_name.md)
give.

## Usage

``` r
tauri_identity(config, app_name)
```

## Arguments

- config:

  List. The effective configuration, or `NULL`.

- app_name:

  Character string. The display name.

## Value

A list with `tauri_version`, `app_slug`, `identifier`, `version` and
`product_name`. Stops as those functions stop.
