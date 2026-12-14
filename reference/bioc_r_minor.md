# The first two numbers of an R version

Bioconductor releases go with the first two numbers of an R version.

## Usage

``` r
bioc_r_minor(r_version)
```

## Arguments

- r_version:

  R version, such as "4.6.2" or "4.6", from `dependencies.r.version` or
  the newest portable R.

## Value

The version as "x.y". Aborts with classes
`shinytauri_bioc_bad_r_version` and `shinytauri_dependency_unresolvable`
when `r_version` has no minor number, such as "4", since
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
stops on it.
