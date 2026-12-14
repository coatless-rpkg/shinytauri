# Copy the Dockerfile for the container strategy and add the app's dependencies

Copy the Dockerfile for the container strategy and add the app's
dependencies

## Usage

``` r
copy_and_bake_dockerfiles(
  output_dir,
  app_type,
  config = NULL,
  manifests = NULL,
  verbose = TRUE,
  dest_dir = fs::path(output_dir, "dockerfiles"),
  dependency_file = fs::path(output_dir, "src", "app", "dependencies.json")
)
```

## Arguments

- output_dir:

  Character. Destination build directory.

- app_type:

  Character. Application type (e.g. `"r-shiny"`, `"py-shiny"`).

- config:

  List of configuration values from the config file, or NULL. Used to
  resolve the runtime version that is written into the `ARG` default
  line of the copied Dockerfile.

- manifests:

  List of parsed dependency files to install, or `NULL` to read
  `dependency_file`.

- verbose:

  Logical. Whether to show progress messages.

- dest_dir:

  Character. The folder the Dockerfile and its entrypoint are copied
  into.
  [`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md)
  passes `<output_dir>/resources/dockerfiles`.

- dependency_file:

  Character. The app's package manifest, passed on to
  [`bake_dockerfile_dependencies()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/bake_dockerfile_dependencies.md).
  [`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md)
  passes `<output_dir>/resources/app/dependencies.json`.
