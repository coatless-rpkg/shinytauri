# Resolve the active \_brand.yml for template rendering

A single app's brand file is `resources/app/_brand.yml`, where
[`copy_app_files()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_app_files.md)
puts the app. A suite reads `_brand.yml` at its root, then the one in
its first app's source folder, the first `apps` entry's `path` resolved
against the root with
[`resolve_config_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_config_path.md).
With neither, the pages get the default colours. That brand styles the
launcher, and the startup page of each app without a `_brand.yml` of its
own.
[`export_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export_multi_app.md)
reads the brands itself and passes the suite's to
[`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md),
so this lookup serves direct callers. Without a root, the root is
skipped and the first app's `path` is read as given, which
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
has already made absolute. A file that does not parse warns
([`read_brand_yml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_brand_yml.md))
and the next one is read.

## Usage

``` r
resolve_brand_yml(output_dir, is_multi_app, suite_root = NULL, apps = NULL)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- is_multi_app:

  Logical whether the project is a multi-app suite.

- suite_root:

  Character or `NULL`. The suite's root, the folder that holds its
  `_shinytauri.yml`.

- apps:

  List or `NULL`. The suite's `apps` entries.

## Value

List with brand settings, or `NULL` for the default colours.
