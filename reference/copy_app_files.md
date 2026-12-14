# Copy the app into the generated Tauri project

Copies the contents of `app_dir` into `<output_dir>/resources/app`.
[`copy_dir_contents()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_dir_contents.md)
copies with `file.copy(recursive = TRUE)`, which copies a symlinked
folder, at any depth, as a real folder. That matters here, because
Tauri's resource copying leaves out symlinked folders without a message.

## Usage

``` r
copy_app_files(
  app_dir,
  output_dir,
  app_type,
  runtime_strategy = NULL,
  verbose = TRUE
)
```

## Arguments

- app_dir:

  Character. The app directory, or the shinylive site for the
  `"shinylive"` strategy.

- output_dir:

  Character. The generated Tauri project directory.

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- runtime_strategy:

  Character. The resolved runtime strategy, or `NULL`.

- verbose:

  Logical. Whether to show progress.

## Value

The path of the copy, invisibly. Stops with class
`shinytauri_shinylive_site_missing` or `shinytauri_app_entry_missing`
when the site or the entry file is missing.

## Details

Then checks that the app arrived: a shinylive site needs `index.html`,
an R Shiny app one of `app.R`, `server.R` or `ui.R`, and a Python Shiny
app `app.py`.
