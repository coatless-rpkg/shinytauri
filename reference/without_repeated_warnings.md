# Run a build call without repeating warnings

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
wraps its call to
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
or
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md)
in this, since its
[`read_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_config.md)
has already warned about an `http://` address for updates, and its
[`validate_signing_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_signing_config.md)
about the signing credentials. Only those two warning classes are
muffled.

## Usage

``` r
without_repeated_warnings(expr)
```

## Arguments

- expr:

  The build call.

## Value

The value of `expr`.
