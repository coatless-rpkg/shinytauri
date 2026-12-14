# Check the GitHub repository of the updates

Both names go into the addresses that the app reads. Only a build needs
them, so
[`read_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_config.md)
does not stop without them.

## Usage

``` r
check_update_repository(config, call = rlang::caller_env())
```

## Arguments

- config:

  List. The configuration.

- call:

  Environment. The call to name in the error.

## Value

`NULL`, invisibly. Stops with class
`shinytauri_update_repository_invalid` when the provider is GitHub and
`updates.github.owner` or `updates.github.repo` is missing or no name.
