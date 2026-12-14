# Check the signature of each file

Check the signature of each file

## Usage

``` r
check_macos_signatures(files, identity, call = rlang::caller_env())
```

## Arguments

- files:

  Character vector of paths.

- identity:

  List. The identity that
  [`choose_signing_identity()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/choose_signing_identity.md)
  gave.

- call:

  Environment. The call to name in the error.

## Value

`TRUE`, invisibly. Stops with class `shinytauri_signing_failed` when a
file is not signed with `identity`, the hardened runtime and a
timestamp.
