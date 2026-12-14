# The app version as Tauri reads it

Tauri needs a semantic version, `major.minor.patch` with an optional
prerelease and build. One or two numbers, such as `"1"` or `"1.2"`, are
padded with zeros to three parts.

## Usage

``` r
tauri_app_version(version)
```

## Arguments

- version:

  Character string. The `app.version` setting.

## Value

Character string, such as `"1.0.0"`. Stops with class
`shinytauri_invalid_app_version` for anything else.

## Details

The check follows the semver crate Tauri reads the version with, so a
version it would refuse stops here, before the CLI runs:

- `major`, `minor` and `patch` have no leading zero and at most 19
  digits, so each fits in a 64-bit unsigned integer.

- The prerelease and the build are parts separated by single dots, each
  part made of letters, digits and hyphens.

- A prerelease part made only of digits has no leading zero.
