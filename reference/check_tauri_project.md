# Check the files of a generated Tauri project

The checks of
[`sitrep_tauri_project()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_project.md)
for a folder that exists. A folder without both
`src-tauri/tauri.conf.json` and `resources/shinytauri.json` is not a
shinytauri project, which is an issue. When it has neither, its other
files are not checked. When it has one, they are. A folder with
`resources/apps-manifest.json` is checked as a suite.

## Usage

``` r
check_tauri_project(results, project_dir, verbose)
```

## Arguments

- results:

  List. The results from
  [`new_sitrep_results()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/new_sitrep_results.md)
  to fill in.

- project_dir:

  Character. The absolute path of the folder.

- verbose:

  Logical. Whether to print what it finds.

## Value

`results`, with the fields and issues filled in.
