# Check the signature of a built app

This is the check that Apple makes of the app as a whole. It does not
look at the programs under `Contents/Resources`, which
[`sign_macos_files()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sign_macos_files.md)
has checked.

## Usage

``` r
check_macos_app(app, identity)
```

## Arguments

- app:

  Character. Path to the `.app`.

- identity:

  List. The identity that signed it.

## Value

`TRUE`, invisibly. Stops with class `shinytauri_signing_failed`.
