# Choose the identity that signs a macOS build

Choose the identity that signs a macOS build

## Usage

``` r
choose_signing_identity(
  found,
  wanted = NULL,
  var = NULL,
  call = rlang::caller_env()
)
```

## Arguments

- found:

  Data frame from
  [`find_signing_identities()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/find_signing_identities.md).

- wanted:

  Character. The whole name, a part of it, or the SHA-1 hash of an
  identity. `NULL` takes the one "Developer ID Application" identity:
  the kind that Gatekeeper accepts from outside the App Store.

- var:

  Character. The variable that gave the certificate that `found` comes
  from, or `NULL` for the user's keychains. A certificate file is taken
  as it is, whatever its name.

- call:

  Environment. The call to name in the errors.

## Value

`list(name, hash)`. Stops with class `shinytauri_signing_no_identity`
when there is none or more than one, and with class
`shinytauri_signing_identity_mismatch` when the certificate in `var` is
not the one wanted.
