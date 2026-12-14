# Hide the secrets in a text

Hide the secrets in a text

## Usage

``` r
mask_secrets(text, env = NULL)
```

## Arguments

- text:

  Character vector, such as the output of a failed command.

- env:

  Named character vector or `NULL`. The environment the command ran in,
  whose secrets can differ from the session's: a key that the session
  names by its path, for one.

## Value

`text` with each value of `SECRET_ENV_VARS`, in this session's
environment or in `env`, replaced by `****`.
