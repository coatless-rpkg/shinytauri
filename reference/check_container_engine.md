# Check for a container engine on the build machine

A container app runs in the end user's Docker or Podman, and the build
does not need one, so an engine that is missing or not running on the
build machine is a warning rather than an error.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
calls this for a container app, and
[`export_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export_multi_app.md)
once for a suite with any container app.

## Usage

``` r
check_container_engine(config, verbose = TRUE)
```

## Arguments

- config:

  List. The configuration; `container.engine` names the engine asked
  for.

- verbose:

  Logical. Whether to report the engine.

## Value

The engine's name, invisibly: the one
[`validate_container_available()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_container_available.md)
found, else `container.engine`, else `"docker"`. Warns with class
`shinytauri_container_engine_unavailable` when no engine is found or it
does not run.
