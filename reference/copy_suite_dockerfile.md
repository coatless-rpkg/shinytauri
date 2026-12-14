# Copy the Dockerfile for a suite's container apps

A suite builds one image, because the container backend reads one
Dockerfile. The image is for the language of the default type when a
container app uses it, and otherwise for the first container app's
language. It installs the packages of every container app of that
language, read from their `resources/apps/<id>/dependencies.json` files.
Container apps in the other language of a mixed suite are not installed
in the image.

## Usage

``` r
copy_suite_dockerfile(
  output_dir,
  config,
  app_types,
  app_strategies,
  default_type,
  verbose = TRUE
)
```

## Arguments

- output_dir:

  Character. The Tauri project directory.

- config:

  List. The suite configuration.

- app_types, app_strategies:

  Character vectors, one entry per app.

- default_type:

  Character. The suite's default app type.

- verbose:

  Logical. Whether to show progress.

## Details

The Dockerfile and its entrypoint go into `resources/dockerfiles/`, with
the entrypoint's hash in the Dockerfile's last line
([`write_entrypoint_hash()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_entrypoint_hash.md)),
whether or not `container.image` is set, as for a single app.
