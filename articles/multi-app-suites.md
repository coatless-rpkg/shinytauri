# Multi-App Suites

One repo, many apps, one launcher. A suite bundles several Shiny apps, R
or Python, into one desktop app. Users open the launcher, pick an app,
and switch whenever they like through the **Apps** menu.

![Three lines leave the launcher, one for each app of a suite, and Apps
\> Back to Launcher returns there. Sales, bundled, has its own R or
Python, until you go back. Forecasts, container, has its own container,
until you go back. Glossary, shinylive, runs in the
window.](figures/multi-app-routing.svg)![Three lines leave the launcher,
one for each app of a suite, and Apps \> Back to Launcher returns there.
Sales, bundled, has its own R or Python, until you go back. Forecasts,
container, has its own container, until you go back. Glossary,
shinylive, runs in the window.](figures/multi-app-routing-dark.svg)

One app of a suite is open at a time, and each can have its own
strategy.

## Layout

A suite is a directory with a `_shinytauri.yml` at the root and an
`apps/` folder. Each subfolder holds a normal Shiny app (`app.R` for R,
`app.py` for Python).

### R suite

The bundled demo at `inst/demos/demo-r-app-suite/`, read live:

    demo-r-app-suite/
    ├── _shinytauri.yml
    └── apps
        ├── about
        │   └── app.R
        ├── dashboard
        │   └── app.R
        └── data-explorer
            └── app.R

### Python suite

The Python demo at `inst/demos/demo-py-app-suite/` adds one file: a
`requirements.txt` at the root that covers every app in the suite.

    demo-py-app-suite/
    ├── _shinytauri.yml
    ├── apps
    │   ├── about
    │   │   └── app.py
    │   ├── dashboard
    │   │   └── app.py
    │   └── data-explorer
    │       └── app.py
    └── requirements.txt

## Configuration

A top-level `apps` array switches shinytauri into suite mode. Each entry
needs three fields (`id`, `name`, `path`) and accepts four optional ones
(`description`, `type`, `runtime_strategy`, `icon`).

### R suite config

Read live from `inst/demos/demo-r-app-suite/_shinytauri.yml`:

``` yaml
app:
  name: "R Shiny Demo Suite"
  slug: "demo-r-app-suite"
  version: "1.0.0"

build:
  type: "r-shiny"

window:
  width: 1100
  height: 750

apps:
  - id: dashboard
    name: "Dashboard"
    description: "Real-time analytics with live-updating stats and charts"
    path: "./apps/dashboard"

  - id: data-explorer
    name: "Data Explorer"
    description: "Browse and analyze built-in R datasets"
    path: "./apps/data-explorer"

  - id: about
    name: "About"
    description: "System information and runtime details"
    path: "./apps/about"
```

### Python suite config

Only `build.type` changes. Read live from
`inst/demos/demo-py-app-suite/_shinytauri.yml`:

``` yaml
app:
  name: "Python Shiny Demo Suite"
  slug: "demo-py-app-suite"
  version: "1.0.0"

build:
  type: "py-shiny"

window:
  width: 1100
  height: 750

apps:
  - id: dashboard
    name: "Dashboard"
    description: "Analytics overview with live-updating stats and charts"
    path: "./apps/dashboard"

  - id: data-explorer
    name: "Data Explorer"
    description: "Browse and analyze built-in datasets"
    path: "./apps/data-explorer"

  - id: about
    name: "About"
    description: "System information and runtime details"
    path: "./apps/about"
```

### Fields in an `apps` entry

| Field | Required | Description |
|----|----|----|
| `id` | Yes | Unique identifier (used in file paths and the apps manifest) |
| `name` | Yes | Display name shown on the launcher card |
| `path` | Yes | Path to the app directory, relative to the suite root |
| `description` | No | Short text shown below the name on the launcher card |
| `type` | No | Override the default `build.type` for this specific app |
| `runtime_strategy` | No | Override the default `build.runtime_strategy` for this specific app |
| `icon` | No | Path to an image for the launcher card, relative to the suite root. If the file is missing, the build warns and the card shows the app’s initial |

Every app inherits `build.type` and `build.runtime_strategy` unless it
overrides them. Suites can mix languages (some `r-shiny`, some
`py-shiny`) and mix strategies (one app on `shinylive`, another on
`system`). Most suites stay uniform, but the overrides are there when
you need them.

## Mixed-strategy suites

A single suite can bundle apps with different runtime strategies. Set a
suite-wide default in `build.runtime_strategy`, then override it per app
where it makes sense. This is handy when one app runs fine in the
browser (shinylive) while another needs a real process for packages that
do not compile to WebAssembly.

``` yaml
# _shinytauri.yml
app:
  name: "Mixed Suite"
  slug: "mixed-suite"
  version: "1.0.0"

build:
  type: "r-shiny"
  runtime_strategy: "shinylive"   # suite default

apps:
  - id: "viewer"
    name: "Data Viewer"
    description: "Lightweight tables and charts"
    path: "./apps/viewer"
    # inherits shinylive from build.runtime_strategy

  - id: "modeler"
    name: "Model Fitter"
    description: "Needs packages that are not in WebR"
    path: "./apps/modeler"
    runtime_strategy: "system"    # overrides the suite default
```

Per-app `runtime_strategy:` overrides the suite default for just that
app. The other apps keep inheriting the default. There is one rule on
mixing: within a single language, all native apps (`system`, `bundled`,
`auto-download`) must use the same strategy. `shinylive` and `container`
apps use their own backends and combine freely with anything. So a suite
can hold a shinylive R app, a bundled R app, and a system Python app,
but it cannot hold both a bundled R app and an auto-download R app, or a
bundled R app and a system R app, because that is two native strategies
for the same language. Export aborts with a message naming the
conflicting apps if you cross that line. The usual platform caveats
still apply (for example, bundled R needs a portable R build for the
target OS).

## Dependencies

R apps can be scanned for dependencies; Python apps cannot. R lets you
skip declaration entirely and rely on the source. Python always asks you
to write a list, just in one of two files. Both languages can also use
`_shinytauri.yml` for explicit declarations, and lists from any source
merge into one install plan.

### R apps

**Automatic.** shinytauri runs
[`renv::dependencies()`](https://rstudio.github.io/renv/reference/dependencies.html)
over each app directory. It picks up
[`library()`](https://rdrr.io/r/base/library.html),
[`require()`](https://rdrr.io/r/base/library.html), `pkg::func()`, and
[`loadNamespace()`](https://rdrr.io/r/base/ns-load.html) references in
the source. Base and recommended R packages (`stats`, `utils`, `MASS`,
`lattice`, and friends) are excluded automatically.

**Explicit.** Add a `dependencies:` block to the suite-level
`_shinytauri.yml`:

``` yaml
dependencies:
  r:
    packages: [shiny, ggplot2, dplyr]
    repos: ["https://cloud.r-project.org"]
```

Source-scan and declared packages merge. Set
`dependencies.auto_detect: false` to skip the renv scan and install only
the declared list.

### Python apps

shinytauri does not parse `import` statements: the module-name to
package-name mapping is unreliable (`import cv2` is `opencv-python`,
`import sklearn` is `scikit-learn`). You declare what gets installed, in
one of two places.

**`requirements.txt` or `pyproject.toml`.** A standard Python manifest
at the suite root. From `pyproject.toml`, shinytauri reads the
`dependencies` list in the `[project]` table. All apps in the suite
share one virtual environment. The demo’s `requirements.txt`:

    shiny
    numpy
    matplotlib

That file covers every app in the suite.

**`_shinytauri.yml`.** Add a `python` section to the same
`dependencies:` block:

``` yaml
dependencies:
  python:
    packages: [shiny, numpy, pandas]
    index_urls: ["https://pypi.org/simple"]
```

Manifest-file and YAML packages merge. Set
`dependencies.auto_detect: false` to skip reading the manifest and
install only the YAML list.

### Container apps

A suite is one desktop app, so its `container` apps share one image,
named after the suite’s slug as described in [Container
Strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/container-strategy.md).
The image installs the packages of every container app in the suite,
from all of their repositories together.

An image holds one language. When the suite’s container apps mix R and
Python, the image is for the language of `build.type` if a container app
uses it, and otherwise for the language of the first container app. The
image runs apps of that language only, so the container apps of the
other language cannot start from it.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
warns and names them. Give those apps another strategy, or put them in a
suite of their own.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
also warns when Python container apps list one package with different
requirements, such as `pandas==2.2.3` and `pandas==2.3.1`, since the
image passes every one to pip.

## Exporting a suite

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
reads the config, sees an `apps` array with two or more entries, and
switches to suite mode. No extra flags.

``` r

library(shinytauri)

# Export the bundled R demo suite
r_suite <- example_app("suite")
export(appdir = r_suite, destdir = "output-r-suite")

# Export a Python suite from your own project
export(appdir = "path/to/my-py-suite", destdir = "output-py-suite")
```

A suite’s name, and from it its slug, come from `app_name` if you pass
it, else `app.name`, else the folder’s name. Set `app.slug` in the
suite’s `_shinytauri.yml` so that renaming the folder does not make
installed copies treat a new build as another app. See
[Configuration](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md).

You do not pass `app_type` or `runtime_strategy`. The YAML owns those
choices, through `build.type` and `build.runtime_strategy`.

All five [runtime
strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md)
(shinylive, system, bundled, auto-download, container) work with suites,
exactly as they do with single apps. Per-app overrides let one suite mix
them, subject to the one-native-strategy-per-language rule described
above.

To check a suite before you build it, run
[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
on its root, as you would on a single app. It reports problems in the
`apps` list first, such as a missing `path` or two native strategies for
one language. It then checks each app in its own folder with its own
type and runtime strategy, and lists the result for each app under its
id. The check fails when any app fails.

``` r

result <- app_check(r_suite)
result$apps$dashboard$pass
```

## Launcher and app switching

The app’s window opens to a launcher page. Each app gets a card with its
name, description, type badge, and icon (your image, or a generated
initial).

Click a card: the app starts, and the window navigates to it. The
**Apps** menu offers “Back to Launcher” (`CmdOrCtrl+L`), which returns
to the card grid.

### One active app

What Back to Launcher does depends on the app’s runtime strategy.

- **Native apps** (`system`, `bundled`, `auto-download`) each start
  their own R or Python process when picked. Back stops it, so one
  process runs at a time.
- **Container apps** run in a container that the app starts when picked.
  Back stops and removes it, so one container runs at a time.
- **Shinylive apps** share one server for the suite, which starts at the
  first shinylive pick. Back leaves it running, and picking another
  shinylive app uses it again.

Only one app is on screen at a time, and the apps of a suite do not
install anything twice.

## Theming a suite

A `_brand.yml` at the suite’s root sets the colors and font of the
launcher, and of the startup, progress and error screens of every app.
An app with a `_brand.yml` of its own uses that one instead, for its
launcher card and its startup screens. Back at the launcher, the suite’s
colors return.

    my-suite/
    ├── _shinytauri.yml
    ├── _brand.yml          # the launcher, beta and gamma
    └── apps/
        ├── alpha/
        │   ├── app.R
        │   └── _brand.yml  # alpha's card and startup screens
        ├── beta/
        │   └── app.R
        └── gamma/
            └── app.R

Without a `_brand.yml` at the root, the first app’s styles the launcher,
and the apps without one of their own use it too. See
[Brand](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/customizations.html#brand)
for the keys that are read, Bootswatch themes, and the settings that win
over a brand.

![The \_brand.yml of the suite leads to the launcher and to the cards
and startup screens of Beta and Gamma. Alpha's own file,
apps/alpha/\_brand.yml, leads to Alpha's card and startup
screen.](figures/brand-sources.svg)![The \_brand.yml of the suite leads
to the launcher and to the cards and startup screens of Beta and Gamma.
Alpha's own file, apps/alpha/\_brand.yml, leads to Alpha's card and
startup screen.](figures/brand-sources-dark.svg)

An app’s own `_brand.yml` styles its card and startup screen. The
suite’s styles everything else.

## Building your own suite

From scratch:

1.  Create a directory with an `apps/` subfolder.
2.  Put each Shiny app in its own subdirectory.
3.  Write `_shinytauri.yml` with an `apps` array listing every app.
4.  For Python suites, add `requirements.txt` at the root.
5.  Run
    [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    on the suite directory.

``` r

# Minimal example: create suite structure, then export
export(appdir = "my-suite", destdir = "my-suite-output")
```

The config file is the single source of truth. Two or more entries in
`apps`, each pointing at a valid app, and shinytauri builds the
launcher, the menu, and the switching logic for you.
