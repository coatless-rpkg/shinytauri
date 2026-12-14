# Embed the runtime of a bundled app in its Tauri project

Resolves the runtime version once and passes that one value both to
[`cached_runtime_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cached_runtime_dir.md)
and to the embedding, so both name the same runtime. Without
`dependencies.r.version` each lookup would ask for the newest portable
R. The links of the cached runtime are checked with
[`check_runtime_links()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_runtime_links.md)
before anything is copied. Then
[`embed_r_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_r_runtime.md)
or
[`embed_python_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_python_runtime.md)
copies the runtime into `<output_dir>/resources` and installs the app's
packages.

## Usage

``` r
embed_bundled_runtime(
  output_dir,
  app_type,
  config,
  platform,
  arch,
  prune,
  verbose = TRUE
)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- config:

  List. The configuration, or `NULL`.

- platform:

  Character. The target platform.

- arch:

  Character. The target architecture.

- prune:

  Logical. The resolved `dependencies.r.prune`, from
  [`resolve_r_prune()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_r_prune.md).
  Python ignores it.

- verbose:

  Logical. Whether to show progress.

## Value

The embedded runtime folder, invisibly. Stops with class
`shinytauri_python_packages_failed` when pip fails, carrying pip's error
output.

## Details

The packages come from `resources/app/dependencies.json` when its
`language` is the app's: for R its `packages` and `repos`, for Python
its `requirements`, else its `packages`, and its `index_urls`. Without
such a file there are no packages; R's repositories are then
`dependencies.r.repos`, then the default, and Python has no index URLs.

[`embed_python_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_python_runtime.md)
only warns when pip fails. Here
[`embed_python_or_stop()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_python_or_stop.md)
turns that warning into an error instead: a bundled app never checks its
packages, so it would fail on the user's machine.
