# Embed a portable Python runtime into a bundled app

ALWAYS installs + copies the interpreter so the shared `runtime/Python`
path exists for suite-wide bundled detection; only the pip install is
gated on a non-empty `packages` set. Warn-only (not abort) on pip
failure; the result is not verified. The packages go to
`runtime/Python/lib/python/site-packages`, which the app puts on
`PYTHONPATH` when it starts Python.

## Usage

``` r
embed_python_runtime(
  output_dir,
  packages,
  index_urls,
  version,
  platform,
  arch,
  verbose = TRUE
)
```

## Arguments

- output_dir:

  Character. The project's `resources` directory.

- packages:

  Character vector. Python package specs (may be empty/NULL).

- index_urls:

  Character vector. PyPI-like index URLs.

- version:

  Character. Resolved Python version (non-NULL from callers).

- platform:

  Character scalar. Target platform.

- arch:

  Character scalar. Target architecture.

- verbose:

  Logical. Whether to display progress.

## Value

Invisibly, the path to the embedded `runtime/Python` directory.
