# Manifest schemas

shinytauri writes three JSON manifests at build time, which the app's
wrapper (`inst/tauri/wrapper/src`) reads on the end user's machine.

## Details

Each manifest carries a `schema_version` field (the
`MANIFEST_SCHEMA_VERSION` constant in R, repeated in the wrapper's
`manifest.rs` and `apps_manifest.rs`). On another version the wrapper
logs a warning and goes on.

### dependencies.json

Written by
[`generate_dependency_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_dependency_manifest.md),
read by `manifest.rs`. Describes the packages an app needs at runtime.

    {
      "schema_version": "2",
      "language": "r" | "python",
      "packages": ["shiny", "bslib", ...],
      "binary_only": true,
      "repos": ["https://cloud.r-project.org"],       // R only
      "index_urls": ["https://pypi.org/simple"],      // Python only
      "bioconductor": {                                // optional, R only
        "per_user": true,                              // the system strategy
        "release_at_build": "3.24",
        "releases": [{"release": "3.24", "r_version": "4.6", "status": "release"}, ...]
      },
      "system_deps": {                                 // optional, R only
        "debian": ["libcurl4-openssl-dev", ...],
        "fedora": ["libcurl-devel", ...]
      }
    }

### runtime-manifest.json

Written by
[`generate_runtime_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_runtime_manifest.md)
(R) and
[`generate_python_runtime_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_python_runtime_manifest.md)
(Python), read by `runtime_manifest.rs`. Tells the auto-download
strategy where to fetch the runtime.

    {
      "schema_version": "2",
      "language": "r" | "python",
      "version": "4.5.3",
      "download_url": "https://...",
      "install_path": "~/.shinytauri/runtimes/R-4.5.3",
      "platform": "win" | "mac" | "linux",
      "arch": "x64" | "arm64",
      "sha256": "..."                                  // optional
    }

### apps-manifest.json

Written by
[`write_apps_manifest()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_apps_manifest.md),
read by `apps_manifest.rs`. Lists a suite's apps for the launcher.

    {
      "schema_version": "2",
      "default_type": "r-shiny",
      "runtime_strategy": "auto-download",
      "apps": [
        {
          "id": "dashboard",
          "name": "Dashboard",
          "description": "...",
          "type": "r-shiny",
          "runtime_strategy": "auto-download",
          "icon": null,
          "theme": { "background": "#222222", "foreground": "#ffffff", "primary": "#375a7f", "...": "..." },
          "serve": { "kind": "native", "path": "src/apps/dashboard", "runtime_strategy": "auto-download" }
        },
        {
          "id": "viewer",
          "name": "Viewer",
          "description": "...",
          "type": "r-shiny",
          "runtime_strategy": "shinylive",
          "icon": null,
          "serve": { "kind": "shinylive", "site": "src/shinylive-site", "subdir": "viewer" }
        },
        {
          "id": "boxed",
          "name": "Boxed",
          "description": "...",
          "type": "r-shiny",
          "runtime_strategy": "container",
          "icon": null,
          "serve": { "kind": "container", "path": "src/apps/boxed" }
        }
      ]
    }

Each app's `theme` holds its shell colours and font, from its own
`_brand.yml` or else the suite's, with the names `shell_theme_vars()`
gives. The launcher colours the app's card from `primary` and
`on_primary`, and the startup page sets every entry as a `--se-<name>`
CSS property when it opens for that app.
