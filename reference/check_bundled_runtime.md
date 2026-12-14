# Check the runtime a bundled project carries

R needs an Rscript that
[`find_bundled_rscript()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/find_bundled_rscript.md)
finds in `resources/runtime/R` and the `library` folder beside it;
Python needs an interpreter that
[`find_bundled_python()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/find_bundled_python.md)
finds in `resources/runtime/Python` and its `lib/python/site-packages`
folder.

## Usage

``` r
check_bundled_runtime(resources, language)
```

## Arguments

- resources:

  Character. The project's `resources` folder.

- language:

  Character. `"r"` or `"python"`.

## Value

`list(executable, issues)`: the Rscript or interpreter, or `NULL`, and
one issue for each missing part.
