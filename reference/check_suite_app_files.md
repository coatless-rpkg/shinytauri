# Check a suite's manifest and the files of its apps

Each problem
[`read_suite_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_suite_manifest.md)
finds in `resources/apps-manifest.json` is an issue. So is each app
whose files are missing: the folder of a native or container app, which
must hold files, and the `index.html` of a shinylive app in the shared
site; and the site's `shinylive` folder, which every shinylive app
loads.

## Usage

``` r
check_suite_app_files(results, project_dir, suite, verbose)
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

`results`, with `app_files` and `suite` filled in and an issue for each
failure.
