# How long the app's name or slug may be

The installers are named after the app and the update files after its
slug. On Linux a file name holds at most 255 bytes, and an app gets the
same limit on every system. The longest name is that of an update file's
signature
([`update_file_names()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/update_file_names.md)),
so this leaves room for the version and that ending.

## Usage

``` r
file_name_room(config = NULL)
```

## Arguments

- config:

  List. The effective configuration, for `app.version`.

## Value

`list(bytes, version)`: the most bytes the name or slug may have, and
the version they go with. Stops with class `shinytauri_version_too_long`
when the version leaves no room.
