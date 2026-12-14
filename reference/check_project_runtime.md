# Check a project's runtime and the links under its resources

For a `native-r` or `native-py` project, `bundled` needs the runtime in
`resources/runtime` with its library
([`check_bundled_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_bundled_runtime.md)),
and `auto-download` needs a runtime manifest the app can use
([`check_runtime_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_runtime_manifest.md)).
A suite's runtimes are checked for each of its apps instead
([`check_suite_runtimes()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_suite_runtimes.md)).
In every project, a link under `resources/` that points to nothing or to
a folder is an issue: Tauri cannot copy the one and leaves out the
other.

## Usage

``` r
check_project_runtime(results, project_dir, settings, verbose, suite = NULL)
```

## Arguments

- results:

  List. The results from
  [`new_sitrep_results()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/new_sitrep_results.md)
  to fill in.

- project_dir:

  Character. The absolute path of the folder.

- settings:

  The parsed `resources/shinytauri.json`, or `NULL`.

- verbose:

  Logical. Whether to print what it finds.

- suite:

  The suite's manifest from
  [`read_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_suite_manifest.md),
  or `NULL` for a single app.

## Value

`results`, with `runtime` filled in and an issue for each failure.
