# The image a container project runs

As the wrapper names it: a configured `container_image` as given when it
holds `@` or a `:` after its last `/`, and otherwise with
`:<container_tag>` added; without one, the app's own image,
`shinytauri/<app_slug>:<container_tag>`. The tag is `latest` when unset.
With no slug, the own image is named for the app type: `r-shiny` (also
when the type is unset), `py-shiny`, or `r-py-shiny` for any other.

## Usage

``` r
project_container_image(backend_config)
```

## Arguments

- backend_config:

  The `backend_config` of `shinytauri.json`, or `NULL`.

## Value

Character. The image's name.
