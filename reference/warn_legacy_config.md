# Warn about a leftover shinyelectron configuration file

shinytauri reads only \_shinytauri.yml. An app moved from shinyelectron
may still hold its \_shinyelectron.yml, whose settings would otherwise
be ignored without a word.
[`read_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_config.md)
calls this when it finds no \_shinytauri.yml, and
[`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md)
before it writes one where none was.

## Usage

``` r
warn_legacy_config(appdir)
```

## Arguments

- appdir:

  Character path to app directory

## Value

`NULL`, invisibly. When \_shinyelectron.yml exists in `appdir`, it first
warns with class `shinytauri_legacy_config_file`, whose field `path`
holds the path of that file.
