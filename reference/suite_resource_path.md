# The folder a manifest value names under the resources folder

The rule that turns a `serve.path`, `serve.site` or legacy `path` of
`apps-manifest.json` into a folder, the same in R and in the wrapper.
The value is split on `/`. It is refused when it is empty, starts with
`/`, or has a segment that is empty, `.` or `..`, or that holds `\`, `:`
or NUL. A first segment that is exactly `src` is dropped, since
shinyelectron's values keep its `src/` folder, and a value with no
segment left is refused: it would name the resources folder itself.

## Usage

``` r
suite_resource_path(value)
```

## Arguments

- value:

  Character. The manifest's value.

## Value

The folder relative to `resources/`, its segments joined by `/`, such as
`"apps/dash"` for `"src/apps/dash"`; `NULL` when the rule refuses the
value.
