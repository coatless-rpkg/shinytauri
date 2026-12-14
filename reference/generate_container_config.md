# Build the container backend configuration

Produces the container-specific settings that
[`backend_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/backend_config.md)
adds to the backend's settings, which the app reads from
`shinytauri.json`. The configured engine is passed through as-is; image
selection and engine auto-detection happen in the app, on the end user's
machine.

## Usage

``` r
generate_container_config(config, app_type = NULL)
```

## Arguments

- config:

  List. Full app configuration.

- app_type:

  Character or NULL. Application type (e.g. `"r-shiny"`, `"py-shiny"`).
  Used to resolve the runtime version for `container_tag` when no BYO
  image is configured. When NULL and no tag is configured, falls back to
  `"latest"`.

## Value

Named list of container settings.
