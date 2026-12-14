# List the code signing identities in the keychains

Reads certificates only, which never asks for permission.

## Usage

``` r
find_signing_identities(keychain = NULL)
```

## Arguments

- keychain:

  Character vector of keychains, or `NULL` for those on the user's
  search list.

## Value

A data frame with `hash`, the SHA-1 hash of the certificate, `name`, and
`valid`, which is `FALSE` for a certificate that this Mac does not trust
or that has expired.
