# Check a suite's launcher icons

The launcher loads each app's `icon` from `ui/`, relative to itself, so
a listed icon that is not there is an issue. An empty `icon` is none:
the launcher shows the app's initial.

## Usage

``` r
check_suite_icons(results, project_dir, suite, verbose)
```

## Arguments

- results:

  List. The results from
  [`new_sitrep_results()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/new_sitrep_results.md)
  to fill in.

- project_dir:

  Character. The absolute path of the folder.

- suite:

  The suite's manifest from
  [`read_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_suite_manifest.md).

- verbose:

  Logical. Whether to print what it finds.

## Value

`results`, with an issue for each missing icon.
