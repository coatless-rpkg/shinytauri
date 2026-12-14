# Embed the bundled Python runtime, and stop when pip fails

Calls
[`embed_python_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_python_runtime.md),
which only warns when pip cannot install the packages, and turns that
warning into an error, carrying pip's error output. A bundled app never
checks its packages, so it would fail on the user's machine. Other
warnings pass through.

## Usage

``` r
embed_python_or_stop(
  resources,
  packages,
  index_urls,
  version,
  platform,
  arch,
  verbose,
  call = rlang::caller_env()
)
```

## Arguments

- resources:

  Character. The project's `resources` folder.

- packages:

  Character vector. The packages or requirement lines to install.

- index_urls:

  Character vector of package index URLs, or `NULL`.

- version:

  Character. The Python version.

- platform:

  Character. The target platform.

- arch:

  Character. The target architecture.

- verbose:

  Logical. Whether to show progress.

- call:

  Environment. The call to name in the error.

## Value

What
[`embed_python_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_python_runtime.md)
returns. Stops with class `shinytauri_python_packages_failed` when pip
fails.
