# Put a directory first on a search path

Put a directory first on a search path

## Usage

``` r
path_with_first(dir, path = Sys.getenv("PATH"))
```

## Arguments

- dir:

  Character string. The directory to put first.

- path:

  Character string. A search path separated by `.Platform$path.sep`.

## Value

Character string. `dir`, then every other non-empty entry of `path` in
order, with any other copy of `dir` removed. Entries are compared after
[`fs::path_tidy()`](https://fs.r-lib.org/reference/path_tidy.html), so
`"/tc/bin/"` is a copy of `"/tc/bin"`.
