# Work out what a build with updates needs

Tauri looks for the private key only after it has compiled the app, so
this looks first.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
calls it too, before it converts the app.

## Usage

``` r
resolve_updates(config, call = rlang::caller_env())
```

## Arguments

- config:

  List. The effective configuration. A path in `updates.pubkey` is
  relative to the working directory.

- call:

  Environment. The call to name in the errors.

## Value

`NULL` when updates are off. Otherwise a list: `pubkey`, the public
key's text, and `env`, the private key and its password for
[`tauri_cli_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_env.md).
Stops with class `shinytauri_update_repository_invalid`,
`shinytauri_update_pubkey_missing`, `shinytauri_update_pubkey_invalid`,
`shinytauri_update_key_missing` or `shinytauri_update_key_unreadable`.
