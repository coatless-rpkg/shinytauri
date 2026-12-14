# Check the runtime manifest of an auto-download project

`resources/<folder>/runtime-manifest.json` must parse and hold
`schema_version` `"2"`, the backend's `language`, an `https`
`download_url` and an `install_path`. A manifest without `sha256` is not
an issue, but the app cannot check the download, which `verbose`
reports.

## Usage

``` r
check_runtime_manifest(resources, language, verbose, folder = "app")
```

## Arguments

- resources:

  Character. The project's `resources` folder.

- language:

  Character. `"r"` or `"python"`, from the backend.

- verbose:

  Logical. Whether to print what it finds.

- folder:

  Character. The app's folder under `resources/`: `"app"` for a single
  app, `"apps/<id>"` for a suite's app.

## Value

`list(manifest, issues)`: the parsed manifest, or `NULL` when it is
missing or does not parse, and one issue for each failure.
