# The app name as Tauri's product name

Tauri names the app bundle, the installers and the Windows install
folder after `productName`, so it must work as a file name: Tauri's
config schema rejects `/ : * ? " < > |`, and a backslash would split a
Windows path. A straight apostrophe breaks the Windows installer's
script in Tauri 2.13.0. So the name gets typographic quotes from
[`smart_quotes()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/smart_quotes.md)
and apostrophes, loses the other characters, and has its whitespace
squished. A name with nothing left becomes the slug. The same rules
apply on every system, and must stay: installed apps are found by their
product name.

## Usage

``` r
tauri_product_name(app_name, app_slug)
```

## Arguments

- app_name:

  Character string. The display name.

- app_slug:

  Character string. The app slug, used when nothing of the name is left.

## Value

Character string. Warns once, with class
`shinytauri_product_name_changed`, when it differs from `app_name`.
