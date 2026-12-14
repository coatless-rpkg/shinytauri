# Check a container project's image and settings

With no `backend_config.container_image`, the wrapper builds the app's
own image from `resources/dockerfiles`, so `Dockerfile` and
`entrypoint.sh` must be there. `container_engine`, when set, must be
`docker` or `podman`, and the image, tag, volumes, env and slug must
pass
[`container_settings_problems()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/container_settings_problems.md).
Each failure is an issue.

## Usage

``` r
check_project_container(results, project_dir, settings, verbose)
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

## Value

`results`, with `container` filled in and an issue for each failure.
