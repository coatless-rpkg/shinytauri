# Extension of a platform's default installer

The demos are published as the installer each system builds without
`build.formats`: a `dmg` on macOS, an NSIS `.exe` on Windows and an
`AppImage` on Linux.

## Usage

``` r
ext_for(platform)
```

## Arguments

- platform:

  Character vector of `"mac"`, `"win"`, or `"linux"`.

## Value

Character vector of file extensions.
