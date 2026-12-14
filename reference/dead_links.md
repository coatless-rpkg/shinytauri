# The links under a folder whose target does not exist

Each link is followed from its own folder, so a relative target is read
against the link's folder, not the working folder.

## Usage

``` r
dead_links(dir)
```

## Arguments

- dir:

  Character. The folder to search.

## Value

A data frame with one row per dead link: `link`, its path, and `target`,
the target as the link holds it.
