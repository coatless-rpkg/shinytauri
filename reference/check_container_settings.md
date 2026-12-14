# Check the container settings before a build

Stops on the first problem
[`container_settings_problems()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/container_settings_problems.md)
finds in `config$container`, so a build with an image name the engine
would refuse, or a volume that would hand the container the user's files
or the engine, fails before anything is built. The wrapper repeats these
checks at launch, where the home folder and the engine's socket are
known.

## Usage

``` r
check_container_settings(config, app_slug, call = rlang::caller_env())
```

## Arguments

- config:

  List. The app's configuration.

- app_slug:

  Character. The app's slug, which names the app's own image when
  `container.image` is not set.

- call:

  The environment the error names as its call.

## Value

`TRUE`, invisibly, when every setting passes. Otherwise an error of the
problem's class: `shinytauri_invalid_container_image`,
`shinytauri_invalid_container_tag`, `shinytauri_invalid_container_env`
or `shinytauri_unsafe_container_volume`.
