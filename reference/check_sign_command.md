# Check a Windows signing command

Check a Windows signing command

## Usage

``` r
check_sign_command(command, call = rlang::caller_env())
```

## Arguments

- command:

  The `signing.win.sign_command` setting: one text, which Tauri splits
  at each space, or a list of `cmd` and `args`.

- call:

  Environment. The call to name in the error.

## Value

The command as Tauri's `signCommand`. Stops with class
`shinytauri_signing_command_invalid` when it has no argument `%1`, which
Tauri replaces with the file to sign.
