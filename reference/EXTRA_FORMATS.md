# Installer formats built only when asked for

The formats `build.formats` takes, with the system that builds each one.
[`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md)
adds them to the bundles of
[`default_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/default_bundles.md).

## Usage

``` r
EXTRA_FORMATS
```

## Format

A named character vector, Tauri's bundle name to platform:

- deb:

  `"linux"`: a package for Debian and Ubuntu

- rpm:

  `"linux"`: a package for Fedora, RHEL and openSUSE

- msi:

  `"win"`: a Windows Installer package, which always installs for all
  users
