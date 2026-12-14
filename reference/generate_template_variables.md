# Build the Whisker template variable list for the shared shell

Constructs the named list passed to
[`whisker::whisker.render()`](https://rdrr.io/pkg/whisker/man/whisker.render.html)
when assembling the Tauri project. Kept separate from
[`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md)
so the variable construction is testable independently.

## Usage

``` r
generate_template_variables(
  app_name,
  app_slug,
  app_type,
  runtime_strategy,
  icon,
  backend_module,
  brand,
  config,
  is_multi_app = FALSE,
  apps_manifest = NULL
)
```

## Arguments

- app_name:

  Character. Display name of the app.

- app_slug:

  Character. Path-safe slug derived from app_name.

- app_type:

  Character. `"r-shiny"` or `"py-shiny"`.

- runtime_strategy:

  Character. Resolved runtime strategy.

- icon:

  Character path to icon file, or NULL.

- backend_module:

  Character. The backend from
  [`resolve_backend_module()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_backend_module.md),
  such as `"native-r"`.

- brand:

  List or NULL. Parsed `_brand.yml` contents if present.

- config:

  List. Effective merged configuration.

- is_multi_app:

  Logical.

- apps_manifest:

  List or NULL. Multi-app manifest entries.

## Value

Named list suitable for Whisker rendering.

## Details

[`write_shinytauri_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_shinytauri_json.md)
writes most of these, such as `backend_config`, to `shinytauri.json` for
the wrapper. The others fill the `{{...}}` placeholders in the pages,
such as `inst/tauri/ui/lifecycle.html`. Adding a new placeholder
requires adding it here.

A double mustache HTML-escapes an entry, so it belongs in HTML markup.
Text in a page's script comes as JSON from
[`json_for_script()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/json_for_script.md).

The pages' colours and font reach them only as `theme_css` and
`launcher_theme_css`, one `--se-<name>: <value>;` line per entry, which
each page places unescaped in its `:root` rule. Every value in them is a
parsed hex colour, a CSS colour checked by `css_color()`, or a font list
checked by `brand_font_stack()`.
