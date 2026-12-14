# How a macOS build is signed

The certificate comes from `APPLE_CERTIFICATE` or `CSC_LINK`, or else
from the user's keychain. `APPLE_SIGNING_IDENTITY`, or else
`signing.mac.identity`, says which identity to use. On a Mac and without
a certificate, the identity is looked up here
([`choose_signing_identity()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/choose_signing_identity.md)).

## Usage

``` r
resolve_mac_signing(config, call = rlang::caller_env())
```

## Arguments

- config:

  List. The effective configuration.

- call:

  Environment. The call to name in the errors.

## Value

A list as
[`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md)
describes, with `certificate`, `wanted`, the identity asked for, and
`identity`.
