# Resolve the Windows installer license against the app directory

`installer.license_file` is written relative to the app directory, while
the build runs inside the generated project. Resolving the path up front
lets the build copy the file into the project, and stops on a missing
file before any runtime is downloaded.

## Usage

``` r
resolve_installer_license(config, appdir)
```

## Arguments

- config:

  List. The effective configuration.

- appdir:

  Character. The app directory the configuration was read from.

## Value

`config`, with `installer$license_file` made absolute when it is set.
Stops with class `shinytauri_invalid_license_file` when it is not a
path, and with class `shinytauri_license_not_found` when there is no
such file.
