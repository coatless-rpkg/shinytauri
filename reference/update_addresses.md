# Where an app finds its updates

Where an app finds its updates

## Usage

``` r
update_addresses(config, version)
```

## Arguments

- config:

  List. The configuration, with updates on.

- version:

  Character. The version being built.

## Value

A list of two addresses. `feed` is that of `latest.json`: on GitHub the
one in the latest release, which is never a prerelease. `files` is that
of the folder with this version's update files: on GitHub the release
with the tag `v<version>`.
