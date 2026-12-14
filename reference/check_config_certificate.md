# Stop when the configured Windows signing certificate does not exist

Tauri would find this only after it has compiled the app, so
[`resolve_windows_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_windows_signing.md)
checks it first.

## Usage

``` r
check_config_certificate(config, call = parent.frame())
```

## Arguments

- config:

  List. The configuration, with paths already resolved.

- call:

  Environment. The function the error is reported from.

## Value

`TRUE`, invisibly, when the certificate is unset or exists. Otherwise
stops with class `shinytauri_config_file_not_found`, or with class
`shinytauri_signing_certificate_unreadable` when it is too long to be a
path, as the text of a certificate is.
