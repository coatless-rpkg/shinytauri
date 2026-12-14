# Check the runtime and tooling an app needs for [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)

A `system` app needs R, or Python with Shiny for Python, and a
`container` app a container engine, on the user's computer.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
does without them, so their absence here is a warning: the app cannot be
tried on this computer. A `shinylive` app needs the shinylive package of
its language. A `bundled` or `auto-download` R app needs a target that
has a portable R.

## Usage

``` r
check_app_runtime(app_type, runtime_strategy, config, verbose, platform = NULL)
```

## Arguments

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- runtime_strategy:

  Character. The app's runtime strategy.

- config:

  List. The configuration.

- verbose:

  Logical. Whether to print the result.

- platform:

  Character or `NULL`. The first target platform, or `NULL` for this
  machine's.

## Value

A list of the `errors`, `warnings` and `info` found.
