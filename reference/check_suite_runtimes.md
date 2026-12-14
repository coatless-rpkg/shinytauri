# Check the runtimes a suite's native apps need

The runtime of each language that has a `bundled` native app, as
[`check_bundled_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_bundled_runtime.md)
checks a single app's, and the runtime manifest in the folder of each
`auto-download` native app
([`check_runtime_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_runtime_manifest.md)).
A native app is an R app when its type starts with `r-` and a Python app
otherwise, as the wrapper picks its backend.

## Usage

``` r
check_suite_runtimes(resources, apps, verbose)
```

## Arguments

- resources:

  Character. The project's `resources` folder.

- apps:

  List. The apps from
  [`read_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_suite_manifest.md).

- verbose:

  Logical. Whether to print what it finds.

## Value

Character. One issue for each failure.
