# Read the public key that a configuration names

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
calls this with the app directory, as the build no longer knows where
`_shinytauri.yml` was. Without updates, or without a key, the
configuration stays as it is, since only a build needs the key.

## Usage

``` r
resolve_update_pubkey(config, base_dir, call = rlang::caller_env())
```

## Arguments

- config:

  List. The effective configuration.

- base_dir:

  Character. The folder that a relative path starts from.

- call:

  Environment. The call to name in the error.

## Value

`config`, with the key's text in `updates$pubkey`.
