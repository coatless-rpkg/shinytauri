# Complete Situation Report

Runs all diagnostic checks and provides a comprehensive report of your
shinytauri setup.

## Usage

``` r
sitrep_shinytauri(project_dir = NULL, verbose = TRUE)
```

## Arguments

- project_dir:

  Character or `NULL`. The exported project to check too. The default,
  `NULL`, checks the current directory when it holds one and otherwise
  leaves this part out.

- verbose:

  Logical. Whether to print detailed output. Default is TRUE.

## Value

Invisibly returns a list with all diagnostic information.

## Examples

``` r
if (FALSE) { # interactive()
# Complete diagnostic check of the current setup
sitrep_shinytauri()

# Get results as a list, without printing
results <- sitrep_shinytauri(verbose = FALSE)

# Check an exported project too
sitrep_shinytauri(tempdir())
}
```
