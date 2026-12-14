# Write the app's pages, settings and assets into the Tauri project

Drops config files that do not exist, checks the tray icon, validates
the slug, normalizes the author, computes the template variables, writes
the Dockerfile and its entrypoint with the app's packages into
`resources/dockerfiles/` for a single app with the container strategy,
naming the entrypoint's hash in the Dockerfile's last line
([`write_entrypoint_hash()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_entrypoint_hash.md)),
and copies the brand assets and the installer license. It then writes
the shell pages into `ui/`
([`write_shell_pages()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_shell_pages.md))
and `resources/shinytauri.json`
([`write_shinytauri_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_shinytauri_json.md)),
with the brand it is given, or else the one that
[`resolve_brand_yml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_brand_yml.md)
finds. A suite writes its pages, the launcher among them, and its
settings too. A suite with a container app gets its Dockerfile from
[`copy_suite_dockerfile()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_suite_dockerfile.md),
which
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md)
calls.

## Usage

``` r
process_templates(
  output_dir,
  app_name,
  app_type,
  runtime_strategy = "shinylive",
  icon = NULL,
  config = NULL,
  is_multi_app = FALSE,
  apps_manifest = NULL,
  platform = NULL,
  verbose = TRUE,
  suite_root = NULL,
  brand = NULL
)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- app_name:

  Character application display name

- app_type:

  Character application type

- runtime_strategy:

  Character resolved runtime strategy

- icon:

  Character path to icon file or NULL

- config:

  List of configuration values from config file (optional)

- is_multi_app:

  Logical whether the project is a multi-app suite

- apps_manifest:

  List of the suite's app manifest entries, or NULL

- platform:

  Character vector of target platforms, used to check that the tray can
  read its icon (see
  [`check_tray_icon()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_tray_icon.md))
  and to see whether an installer shows the license. `NULL` means the
  current platform.

- verbose:

  Logical whether to show progress

- suite_root:

  Character or `NULL`. A suite's root, the folder that holds its
  `_shinytauri.yml`, where
  [`resolve_brand_yml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_brand_yml.md)
  looks for the suite's brand first. Unused for a single app.

- brand:

  A parsed `_brand.yml` for the shell's pages, or `NULL` to read the one
  the build holds (see
  [`resolve_brand_yml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_brand_yml.md)).
  A suite passes its own, read from its source folders, or an empty list
  when it has none.
