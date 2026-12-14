# Read the certificate that a variable gives

Read the certificate that a variable gives

## Usage

``` r
signing_certificate(vars, call = rlang::caller_env())
```

## Arguments

- vars:

  Named character vector: the variables that can give the certificate,
  as a path or as base64 text, each with the variable of its password.

- call:

  Environment. The call to name in the error.

## Value

`NULL` when none is set. Otherwise a list for the first that is: `var`,
its name; `path`, the absolute path, or `bytes`, the decoded text;
`password`, possibly empty; and `password_var`. Stops with class
`shinytauri_signing_certificate_unreadable` when the value is neither.
