# The reasons a parsed apps manifest is refused

R's copy of the rules the wrapper applies to `apps-manifest.json`: the
problems
[`resolve_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_suite_manifest.md)
finds, without the apps it resolves.
[`read_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_suite_manifest.md)
also gives the reasons for a file that cannot be read or is not strict
JSON.

## Usage

``` r
suite_manifest_problems(manifest)
```

## Arguments

- manifest:

  The manifest as `jsonlite::read_json(simplifyVector = FALSE)` reads
  it.

## Value

Character. The reasons, empty when the manifest passes.
