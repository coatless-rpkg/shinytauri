# The bundles in a project's dist folder

Lists the files in `dist/` and in its per-target folders. A macOS `.app`
is a folder: it is listed once, without the files inside it.

## Usage

``` r
dist_bundles(dist)
```

## Arguments

- dist:

  Character. The path of `dist/`.

## Value

Character vector of paths relative to `dist/`; empty when the folder is
missing or empty.
