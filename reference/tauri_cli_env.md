# Environment for the Tauri CLI

Starts from this session's environment, leaves out every variable of
`SIGNING_ENV_VARS`, and adds the given ones. Tauri signs with whatever
it finds: an `APPLE_CERTIFICATE` left over from another build would stop
an unsigned one, and Apple credentials would send it to Apple's notary.

## Usage

``` r
tauri_cli_env(rust_env = NULL, values = character())
```

## Arguments

- rust_env:

  Character vector from
  [`rust_subprocess_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_subprocess_env.md):
  `"current"` and named values, or `NULL`.

- values:

  Named character vector of further values, such as those of
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md).

## Value

Named character vector, the whole environment for
[`processx::run()`](http://processx.r-lib.org/reference/run.md).

## Details

At its debug level the CLI prints the commands it runs, passwords
included. So when a secret is in the environment, the level is fixed at
0 and `RUST_LOG`, which can raise it too, is left out.
