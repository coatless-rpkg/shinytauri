# Check the menu, tray and About settings written to shinytauri.json

Checks the four settings that nothing else checks:

- `menu.template`, with
  [`check_menu_template()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_menu_template.md).

- `menu.help_url` must be one text that starts with `http://`,
  `https://` or `mailto:`; otherwise this warns with class
  `shinytauri_invalid_help_url` and leaves it out. `""` counts as unset.

- `tray.tooltip` must be one text or one number; otherwise this warns
  with class `shinytauri_invalid_tray_tooltip` and gives the app name.
  Line breaks become spaces, in the app name too.

- the author's email must hold one `@`, and no whitespace or any of
  `?&#%<>`, which could add headers to the `mailto:` link; otherwise
  this warns with class `shinytauri_invalid_app_email` and leaves it
  out.

## Usage

``` r
check_shell_settings(vars)
```

## Arguments

- vars:

  Named list from
  [`generate_template_variables()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_template_variables.md).

## Value

`list(menu, tray, about)`, each a list without `NULL` members:

- `menu`: `enabled`, `template`, `show_dev_tools` and `help_url`.

- `tray`: `enabled`, `minimize_to_tray`, `close_to_tray`, `tooltip` and
  `icon`, the file name under `resources/assets/`, only for a `.png`.

- `about`: `description`, `author`, `email`, `homepage` and `copyright`.
  Empty when none is set.
