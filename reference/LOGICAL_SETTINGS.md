# Settings that take only true or false

The dotted names of the settings
[`check_logical_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_logical_settings.md)
checks. The Windows installer flags and `dependencies.r.prune` take only
true or false as well, but are left out:
[`config_flag()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/config_flag.md)
reads those, with its own rules.

## Usage

``` r
LOGICAL_SETTINGS
```
