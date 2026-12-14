# Run a process that installs part of the Rust toolchain

Every process that
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
starts goes through here. It runs with no time limit, since a toolchain
download can take minutes.

## Usage

``` r
run_toolchain_install(command, args, env = NULL, verbose = TRUE)
```

## Arguments

- command:

  Character string. The program to run.

- args:

  Character vector. Its arguments.

- env:

  Named character vector or `NULL`. The `env` argument of
  [`processx::run()`](http://processx.r-lib.org/reference/run.md);
  `NULL` runs in the current environment.

- verbose:

  Logical. Whether to show the process's output as it runs.

## Value

`list(status, stdout, stderr)`. Never throws: a process that cannot
start gives status `1` with the error message as `stderr`.
