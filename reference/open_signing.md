# Make a build's signing credentials ready to use

A certificate given as base64 text becomes a file in a private folder of
the session's temporary folder. On macOS the certificate goes into a
temporary keychain there
([`create_signing_keychain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/create_signing_keychain.md)),
so that both R and Tauri find its identity. Call
[`close_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/close_signing.md)
when the build ends, however it ends. A build that was killed could not,
so on macOS this first removes what such a build left
([`remove_leftover_keychains()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/remove_leftover_keychains.md)).

## Usage

``` r
open_signing(signing, verbose = TRUE)
```

## Arguments

- signing:

  List from
  [`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md),
  or `NULL` for an unsigned build.

- verbose:

  Logical. Whether to say what signs the build.

## Value

`signing` with `conf` and `env` completed, and with `dir`, the private
folder, when there is one. `NULL` for an unsigned build.
