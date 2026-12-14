# Read configuration file

Reads and parses \_shinytauri.yml from the app directory. If the file
doesn't exist, returns default configuration, after a warning from
[`warn_legacy_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/warn_legacy_config.md)
when the directory holds a \_shinyelectron.yml.

## Usage

``` r
read_config(appdir)
```

## Arguments

- appdir:

  Character path to app directory

## Value

List of configuration values (merged with defaults)
