# Render one shell page template into `ui/`

Renders the template with whisker and writes the page as UTF-8 with LF
line endings on every OS.

## Usage

``` r
render_shell_page(ui_dir, name, vars)
```

## Arguments

- ui_dir:

  Character. The project's `ui/` folder.

- name:

  Character. The template's file name under `inst/tauri/ui`, which the
  rendered page keeps.

- vars:

  Named list from
  [`generate_template_variables()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_template_variables.md).

## Value

The path of the rendered page.
