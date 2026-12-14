# Read a suite's apps manifest as the wrapper reads it

Applies the wrapper's rules to `apps-manifest.json`, with the reasons it
gives. A JSON `null` counts as a missing member. An app's kind is
`serve.kind`, else `shinylive` or `container` when its own
`runtime_strategy` is one of those, else `native`; its strategy is
`serve.runtime_strategy`, else its own, else the manifest's; its type is
`type`, else `default_type`, else `r-shiny`. A native or container app's
folder is `serve.path`, else `serve.site`, else `path`, and a shinylive
app's site is `serve.site`, else `src/shinylive-site`, each through
[`suite_resource_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/suite_resource_path.md).

## Usage

``` r
read_suite_manifest(path)
```

## Arguments

- path:

  Character. The path of `apps-manifest.json`.

## Value

`list(apps, site, problems)`. `problems` holds the reasons, and is empty
when the file passes. Then `apps` holds one
`list(id, kind, folder, subdir, strategy, type, icon)` per app, `folder`
relative to `resources/` (`NULL` for a shinylive app) and `icon` `NULL`
when there is none, and `site` is the shinylive site relative to
`resources/`, or `NULL` when no app is a shinylive app. When the file is
refused, `apps` is empty and `site` is `NULL`.

## Details

The file must be strict JSON, as the wrapper's reader requires:
[`jsonlite::read_json()`](https://rdrr.io/pkg/jsonlite/man/read_json.html)
reads `//` and `/* */` comments and skips a leading byte-order mark, so
the file's text also goes through
[`jsonlite::validate()`](https://rdrr.io/pkg/jsonlite/man/validate.html),
which refuses both.

Problems at the top of the file end the reading. Each app then gives at
most its first problem, in the order the rules are listed, and the ids
and sites are compared across the apps that pass.
