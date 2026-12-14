# Install a portable R distribution

Downloads and caches a portable R build. Follows the same pattern as
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md).

## Usage

``` r
install_r_portable(
  version = NULL,
  platform = NULL,
  arch = NULL,
  force = FALSE,
  verbose = TRUE
)
```

## Arguments

- version:

  Character string. R version to install. If NULL, installs latest.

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

Character string. Path to the installed R directory.

## See also

[`install_python_standalone()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_python_standalone.md),
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
for other runtime installers;
[`r_executable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/r_executable.md)
to find the installed Rscript path.

## Examples

``` r
if (FALSE) { # interactive()
# Install latest R release
install_r_portable()

# Install specific version for a target platform
install_r_portable(version = "4.4.0", platform = "win", arch = "x64")
}
```
