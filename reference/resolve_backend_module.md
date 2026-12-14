# Determine the backend for an app type and runtime strategy

The name goes into `shinytauri.json` as `backend`, which tells the
wrapper how to serve the app.

## Usage

``` r
resolve_backend_module(app_type, runtime_strategy)
```

## Arguments

- app_type:

  Character string. The app type.

- runtime_strategy:

  Character string. The resolved runtime strategy.

## Value

Character string. The backend: `"shinylive"`, `"native-r"`,
`"native-py"` or `"container"`.
