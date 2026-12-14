# Apply the manifest rules to one app of a parsed apps manifest

Apply the manifest rules to one app of a parsed apps manifest

## Usage

``` r
resolve_suite_app(entry, n, top)
```

## Arguments

- entry:

  The app's entry.

- n:

  Integer. The app's position, from 1.

- top:

  The manifest's top level, as a named list.

## Value

`list(problem)` with the app's first problem, or the app as
[`read_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_suite_manifest.md)
gives it, with its shinylive `site` added.
