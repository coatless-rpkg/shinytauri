# How a Linux build is signed

Only with `signing.linux.gpg_sign`, and only by environment variables.
An AppImage is signed with the key that `GPG_KEY` names in GnuPG's
keyring, and the build fails when that fails. An rpm is signed with the
key in `TAURI_SIGNING_RPM_KEY`. Tauri cannot sign a deb.

## Usage

``` r
resolve_linux_signing(config, bundles, call = rlang::caller_env())
```

## Arguments

- config:

  List. The effective configuration.

- bundles:

  Character vector. The bundles, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

- call:

  Environment. The call to name in the errors.

## Value

A list as
[`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md)
describes.
