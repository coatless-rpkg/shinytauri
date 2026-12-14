# Install a portable Python distribution

Downloads and caches a portable Python build from
python-build-standalone.

## Usage

``` r
install_python_standalone(
  version = NULL,
  platform = NULL,
  arch = NULL,
  force = FALSE,
  verbose = TRUE
)
```

## Arguments

- version:

  Character string. Python version to install (e.g., `"3.14.6"`). If
  NULL, the maintained pin in
  `SHINYTAURI_DEFAULTS$runtime_versions$python$version` is used.

- platform:

  Character string. Target platform.

- arch:

  Character string. Target architecture.

- force:

  Logical. Whether to reinstall if already cached.

- verbose:

  Logical. Whether to show progress. The warning that a download cannot
  be checked against a published checksum always comes.

## Value

Character string. Path to the installed Python directory.

## See also

[`install_r_portable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_r_portable.md),
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
for other runtime installers;
[`python_executable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/python_executable.md)
to find the installed Python path.

## Examples

``` r
if (FALSE) { # interactive()
# Install default Python version
install_python_standalone()

# Install specific version
install_python_standalone(version = "3.12.0")
}
```
