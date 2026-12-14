# Write a suite's apps manifest

Writes `apps-manifest.json`, which holds `schema_version`, the app
entries, the suite's default type and its runtime strategy. Both copies,
the staging one under `destdir` and the project's under `resources/`,
are written here, so they hold the same bytes.

## Usage

``` r
write_apps_manifest(path, apps_manifest, default_type, runtime_strategy)
```

## Arguments

- path:

  Character. The file to write.

- apps_manifest:

  List. The app entries, in the suite's order.

- default_type:

  Character. The suite's default app type.

- runtime_strategy:

  Character. The suite's runtime strategy.

## Value

`path`, invisibly.
