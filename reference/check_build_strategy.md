# Stop for a strategy that cannot be built for the target

R and Python Shiny apps build under every strategy, `"container"`
included. The one rule left is the Linux rule for R runtimes, which
[`check_r_runtime_platform()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_r_runtime_platform.md)
checks.

## Usage

``` r
check_build_strategy(
  app_type,
  runtime_strategy,
  platform,
  call = rlang::caller_env()
)
```

## Arguments

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- runtime_strategy:

  Character. The runtime strategy.

- platform:

  Character vector. The target platforms.

- call:

  Environment. The call to name in the error.

## Value

`TRUE`, invisibly, when the build can go on. Otherwise stops with class
`shinytauri_r_runtime_unsupported`.
