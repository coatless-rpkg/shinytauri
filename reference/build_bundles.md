# Every bundle a build makes

The bundles of
[`default_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/default_bundles.md)
and the formats in `build.formats` that `platform` builds (see
[EXTRA_FORMATS](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/EXTRA_FORMATS.md)).
Formats of another system are left out: the Tauri CLI refuses them, and
one `_shinytauri.yml` can serve a build on each system. All that depends
on the bundles asks here, so `tauri.conf.json`, the CLI's `--bundles`,
the copies in `dist/` and the checks agree.

## Usage

``` r
build_bundles(platform, config = NULL)
```

## Arguments

- platform:

  Character vector of target platforms.

- config:

  List. The effective configuration, or `NULL`.

## Value

Character vector of Tauri bundle names, the default ones first.
