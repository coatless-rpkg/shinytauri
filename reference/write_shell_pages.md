# Write the shell pages into a generated Tauri project

Renders the `lifecycle.html` template with the template variables into
`<output_dir>/ui/lifecycle.html`, written as UTF-8, and copies
`bridge.js` and the Resource Usage window's `usage.html` unchanged
beside it. For a suite (`vars$is_multi_app` is `TRUE`) it also renders
`launcher.html` there. The `ui/` folder is the project's `frontendDist`.
The pages load `bridge.js` with a script tag, so only the shell pages
get the bridge to the wrapper, never the app's own page.

## Usage

``` r
write_shell_pages(output_dir, vars)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- vars:

  Named list from
  [`generate_template_variables()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_template_variables.md).

## Value

Invisibly, the paths of the rendered `lifecycle.html`, of `bridge.js`,
of `usage.html` and, for a suite, of the rendered `launcher.html`.
