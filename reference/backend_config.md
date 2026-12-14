# The backend's settings

The wrapper reads these from `backend_config` in `shinytauri.json`. For
the container strategy, and for a suite with a container app, they also
hold the image, engine and volume settings from
[`generate_container_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_container_config.md),
so `_shinytauri.yml` container settings reach the running app.

## Usage

``` r
backend_config(
  runtime_strategy,
  app_type,
  app_slug,
  config,
  container = identical(runtime_strategy, "container")
)
```

## Arguments

- runtime_strategy:

  Character. Resolved runtime strategy.

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- app_slug:

  Character. Path-safe slug derived from the app name.

- config:

  List. Effective merged configuration.

- container:

  Logical. Whether to add the container settings. By default, when the
  strategy is `"container"`; a suite passes `TRUE` when any of its apps
  is a container app.

## Value

Named list without `NULL` members.
