# Check the signing settings and credentials

Runs the checks of
[`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md),
which a signed build runs again before it writes anything. Nothing is
written or changed here.

## Usage

``` r
validate_signing_config(
  config,
  platform = NULL,
  sign = isTRUE(config$signing$sign)
)
```

## Arguments

- config:

  List. The effective configuration.

- platform:

  Character string. Target platform ("mac", "win", "linux").

- sign:

  Logical. Whether the build is signed.
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  and
  [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
  pass the value their `sign` argument resolves to, which can turn
  signing on when `signing.sign` is off. Defaults to `signing.sign`.

## Value

`NULL`, invisibly. Stops or warns as
[`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md)
does.
