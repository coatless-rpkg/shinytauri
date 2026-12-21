# Project Situation Report

Checks whether a directory holds a Tauri project made by
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
or
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
(the `tauri-app` folder of an export) and diagnoses common
project-related issues. It only reads the project: it never writes to it
and never goes online.

## Usage

``` r
sitrep_tauri_project(project_dir = ".", verbose = TRUE)
```

## Arguments

- project_dir:

  Character. Path to the project directory. Default is current
  directory.

- verbose:

  Logical. Whether to print detailed output. Default is TRUE.

## Value

Invisibly returns a list with project diagnostic information: `issues`
and `recommendations`, and

- `project_dir`, the absolute path checked;

- `is_tauri_project`, `TRUE` when both `src-tauri/tauri.conf.json` and
  `resources/shinytauri.json` exist;

- `tauri_conf`: `exists`, `valid`, and the `product_name` and
  `identifier` it sets, or `NULL`;

- `cargo_toml`: `exists`, and the `tauri_version` that
  `src-tauri/Cargo.toml` asks for, or `NULL`;

- `shinytauri_json`: `exists`, `valid`, and the `backend` it names, or
  `NULL`;

- `app_files`: `exists`, `TRUE` when `resources/app` holds files, and
  `type`, `"shinylive"` when it holds `index.html`, else `"native"`. For
  a suite, `exists` is `TRUE` and `type` is `"suite"`: a manifest that
  does not pass and each app whose files are missing are issues;

- `suite`: for a suite, `apps`, the ids of the apps its manifest lists,
  or none when the manifest does not pass. For a single app, `NULL`;

- `ui`: `missing`, the shell pages missing from `ui/`, the launcher page
  among them for a suite;

- `runtime`: `strategy`, the `runtime_strategy` that `shinytauri.json`
  names, or `NULL`; `executable`, the Rscript or Python interpreter that
  a `bundled` R or Python app carries in `resources/runtime`, or `NULL`;
  `manifest`, the `resources/app/runtime-manifest.json` of an
  `auto-download` app, or `NULL`; and `links`, the links under
  `resources/` that point to nothing or to a folder, relative to the
  project. A missing runtime or library, a manifest the app cannot use,
  and each such link are issues. A suite's runtimes are checked for each
  language with a `bundled` app and in the folder of each
  `auto-download` app, and its `executable` and `manifest` are `NULL`;

- `container`: for a `container` project, or a suite with a container
  app, `image`, the image the app runs; `label`, the first 12 characters
  of the SHA-256 of `resources/dockerfiles/Dockerfile` when the app
  builds its own image, or `NULL`; and `engine`, the `container_engine`
  it names, or `NULL`. For any other project, `NULL`. An engine other
  than `docker` or `podman`, each container setting the build would
  refuse and, when the app builds its own image, a missing Dockerfile or
  entrypoint are issues;

- `dist`: `files`, the bundles in `dist/`, relative to it. An empty
  `dist/` is not an issue.

## Details

A project with `resources/apps-manifest.json` is a multi-app suite. Its
manifest must pass the checks the app makes when it reads the file, and
each app it lists needs its files: a native or container app its folder
under `resources/`, a shinylive app its `index.html` in the shared site,
which needs its `shinylive` folder. The launcher page and each listed
icon must be in `ui/`.

## Examples

``` r
# Check the current directory for a shinytauri project
sitrep_tauri_project()
#> 
#> ── Project Report ──────────────────────────────────────────────────────────────
#> ℹ Checking directory: /home/runner/work/shinytauri/shinytauri/_site/reference
#> ✖ Neither src-tauri/tauri.conf.json nor resources/shinytauri.json found
#> ℹ This does not appear to be a shinytauri project
#> ! Found 1 issue
#> 
#> ── Recommendations ──
#> 
#> ℹ Create the project again with build_tauri_app() or export()

# Check a specific directory
sitrep_tauri_project(tempdir())
#> 
#> ── Project Report ──────────────────────────────────────────────────────────────
#> ℹ Checking directory: /tmp/RtmpjtD3ne
#> ✖ Neither src-tauri/tauri.conf.json nor resources/shinytauri.json found
#> ℹ This does not appear to be a shinytauri project
#> ! Found 1 issue
#> 
#> ── Recommendations ──
#> 
#> ℹ Create the project again with build_tauri_app() or export()
```
