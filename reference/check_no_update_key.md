# Stop when a folder of an app holds a private update key

The build copies the folder whole, with updates on or off, so the key
would be in every installed app.

## Usage

``` r
check_no_update_key(dir, call = rlang::caller_env())
```

## Arguments

- dir:

  Character. The app's folder.

- call:

  Environment. The call to name in the error.

## Value

`NULL`, invisibly. Stops with class `shinytauri_update_key_in_app`.
