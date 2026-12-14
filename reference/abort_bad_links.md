# Stop with a list of links

Stop with a list of links

## Usage

``` r
abort_bad_links(
  header,
  links,
  targets,
  hint,
  class,
  call = rlang::caller_env()
)
```

## Arguments

- header:

  Character. The first line, plain text: cli reads it as a template, so
  it must not hold a path.

- links, targets:

  Character vectors. Each link and its target.

- hint:

  Named character vector. The `"i"` bullets after the list.

- class:

  Character. The error class.

- call:

  Environment. The call to name in the error.

## Value

Does not return: stops with `class`.
