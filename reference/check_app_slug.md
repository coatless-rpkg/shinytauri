# Check the app slug before a build starts

The build uses the slug only when it assembles the Tauri project, after
the conversion and any runtime download. Checking it right after
[`resolve_app_slug()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_app_slug.md)
reports an invalid `app.slug`, or a name and directory that give no
slug, before that work.

## Usage

``` r
check_app_slug(slug, config = NULL)
```

## Arguments

- slug:

  The resolved slug, or `NULL` when none could be derived.

- config:

  List. The effective configuration, for `app.version`, which limits the
  slug's length
  ([`file_name_room()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/file_name_room.md)).

## Value

Invisible `TRUE`; aborts otherwise.
