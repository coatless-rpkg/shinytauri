# Run the signer of the Tauri CLI

The one place that runs `cargo-tauri signer`, so tests replace it.

## Usage

``` r
run_update_signer(cli, args, env)
```

## Arguments

- cli:

  Character. Path to `cargo-tauri`, from
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md).

- args:

  Character vector. The arguments.

- env:

  Named character vector. The environment, from
  [`tauri_cli_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_env.md).

## Value

The [`processx::run()`](http://processx.r-lib.org/reference/run.md)
result, whatever the exit status.
