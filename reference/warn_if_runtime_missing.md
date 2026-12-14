# Warn when the build machine has no runtime for a system app

An app with the `"system"` strategy runs on the end user's R or Python,
and the bundle does not need one, so a runtime missing on the build
machine is a warning rather than an error.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
calls this for a system app, and
[`export_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export_multi_app.md)
once per language that a system app of the suite uses.

## Usage

``` r
warn_if_runtime_missing(app_type)
```

## Arguments

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

## Value

`NULL`, invisibly. Warns, with the reason under `"i"`, when
[`validate_r_available()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_r_available.md)
or
[`validate_python_available()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_python_available.md)
stops.
