# Make a keychain that holds one certificate

The keychain gets a random password and is put first on the user's
search list, where Tauri's codesign finds it, before a keychain that has
the same certificate but would ask for permission to use it. The login
keychain is not touched.
[`remove_signing_keychain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/remove_signing_keychain.md)
undoes all of it, also when a step here fails.

## Usage

``` r
create_signing_keychain(
  path,
  certificate,
  wanted = NULL,
  call = rlang::caller_env()
)
```

## Arguments

- path:

  Character. The keychain's path, in a folder that only this user can
  read. Its file name must be unique.

- certificate:

  List from
  [`signing_certificate()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/signing_certificate.md),
  with `path` set.

- wanted:

  Character. The identity asked for, or `NULL`.

- call:

  Environment. The call to name in the errors.

## Value

The identity, from
[`choose_signing_identity()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/choose_signing_identity.md).
Stops with class `shinytauri_signing_keychain_failed` when macOS refuses
a step, and with class `shinytauri_signing_certificate_unreadable` when
the certificate or its password is wrong.
