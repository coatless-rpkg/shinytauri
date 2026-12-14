# Check that the private key can sign for the public key

Signs a small file. A wrong password would fail the build only once the
app is compiled, and Tauri only warns when the two keys do not belong
together: the installed apps would then refuse every update.

## Usage

``` r
check_update_key(updates, cli, call = rlang::caller_env())
```

## Arguments

- updates:

  List from
  [`resolve_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_updates.md).

- cli:

  Character. Path to `cargo-tauri`, from
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md).

- call:

  Environment. The call to name in the errors.

## Value

`NULL`, invisibly. Stops with class `shinytauri_update_key_refused` when
the key cannot sign, and with class `shinytauri_update_key_mismatch`
when it belongs to another public key.
