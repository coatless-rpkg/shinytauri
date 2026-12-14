# Check that a folder is a safe place for a private key

The build copies an app folder's files into the app, and a key in a git
repository is one commit away from being public. Links are followed, so
a link into such a folder counts as the folder.

## Usage

``` r
check_update_key_place(path, call = rlang::caller_env())
```

## Arguments

- path:

  Character. The absolute path of the private key to write.

- call:

  Environment. The call to name in the errors.

## Value

`NULL`, invisibly. Stops with class `shinytauri_update_key_in_app` in
the folder of a Shiny app or below it, and with class
`shinytauri_update_key_not_ignored` in a git repository, unless git says
that it ignores the file.
