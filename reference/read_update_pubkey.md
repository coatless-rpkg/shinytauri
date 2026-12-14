# Read the public key of the updates

Read the public key of the updates

## Usage

``` r
read_update_pubkey(
  value,
  base_dir,
  arg = "updates.pubkey",
  call = rlang::caller_env()
)
```

## Arguments

- value:

  The `updates.pubkey` setting: the key's text, or the path of its
  `.pub` file.

- base_dir:

  Character. The folder that a relative path starts from.

- arg:

  Character. The name of the setting, for the error.

- call:

  Environment. The call to name in the error.

## Value

The key's text on one line. Stops with class
`shinytauri_update_pubkey_invalid` when there is no public key, and with
class `shinytauri_update_pubkey_private` as well for a private key.
Neither error shows the value.
