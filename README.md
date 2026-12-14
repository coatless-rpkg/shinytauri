

<!-- README.md is generated from README.qmd. Please edit that file -->

# shinytauri <a href="https://r-pkg.thecoatlessprofessor.com/shinytauri/"><picture><source media="(prefers-color-scheme: dark)" srcset="man/figures/logo-dark.svg"><img src="man/figures/logo.svg" align="right" width="170" alt="The logo of shinytauri: the words Shiny and tauri in the window of an app, with a star on each i."/></picture></a>

<!-- badges: start -->

[![R-CMD-check](https://github.com/coatless-rpkg/shinytauri/actions/workflows/R-CMD-check.yaml/badge.svg)](https://github.com/coatless-rpkg/shinytauri/actions/workflows/R-CMD-check.yaml)
<img src="https://img.shields.io/badge/Status-Prototype-orange" alt="Prototype">
<img src="https://img.shields.io/badge/Status-Experimental-blue" alt="Experimental">
<!-- badges: end -->

**Shiny as a Tauri app.** shinytauri turns any Shiny app, in R or
Python, into a desktop application for macOS, Windows, and Linux. No web
server, no browser tab, no deployment infrastructure. Just an `.app`,
`.exe`, or AppImage your users double-click to open.

<picture><source media="(prefers-color-scheme: dark)" srcset="man/figures/pipeline-overview-dark.svg"><img src="man/figures/pipeline-overview.svg" width="100%" alt="The path of a Shiny app to the desktop. A file app.R or app.py goes through export(). The result is the same app, in a window of its own, on three computers: from a .dmg on macOS, from an .exe on Windows and from an .AppImage on Linux."/></picture>

> **Developer certificates:** without one, macOS blocks your app until
> the user allows it, and Windows warns about it. [Code
> Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.html)
> covers the certificates and the setup.
> [Apptrope](https://apptrope.caffeinatedmath.com) needs no certificate
> from you: you send one file, and people open it in Apptrope, a free
> desktop app for macOS, Windows and Linux that runs Shiny apps in R and
> Python. Its
> [documentation](https://apptrope.caffeinatedmath.com/docs/index.html)
> has the steps.

> **shinytauri is experimental.** It brings
> [shinyelectron](https://github.com/coatless-rpkg/shinyelectron) to
> [Tauri](https://tauri.app/): single apps and multi-app suites, in R
> and Python, build and run under all five runtime strategies, for the
> system they are built on, and installed apps can update themselves.
> Every change is tested on macOS, Windows and Linux.

## Install

Install the development version from GitHub:

``` r
# install.packages("pak")
pak::pak("coatless-rpkg/shinytauri")
```

By default shinytauri converts your app with shinylive, so install that
too: `install.packages("shinylive")` for R apps, `pip install shinylive`
for Python apps.

## Quick start

``` r
library(shinytauri)

# Check your system
sitrep_shinytauri()

# Try a bundled demo
export(
  appdir  = example_app("r"),
  destdir = "~/Desktop/my-first-app",
  run_after = TRUE
)
```

That’s the whole workflow: one call converts your app, wraps it in
Tauri, builds a distributable, and launches it. The first export
compiles the desktop shell and can take several minutes; later exports
reuse it.

## Supported apps

shinytauri supports two app types, autodetected from the contents of
your `appdir`:

- `r-shiny`: detected from `app.R` or `ui.R` + `server.R`
- `py-shiny`: detected from `app.py`

Both types work with five **runtime strategies** for delivering the app
to the end user:

| Strategy | Includes | First Launch | User Needs | Best For |
|----|----|----|----|----|
| `shinylive` | Tauri + WASM bundle | Works offline | Nothing | Simple apps; deps that run in WebR or Pyodide (default) |
| `bundled` | Tauri + R/Python runtime | Works offline | Nothing | Offline distribution; predictable runtime |
| `auto-download` | Tauri + downloader | Needs internet | Nothing | Public distribution; smaller download |
| `system` | Tauri only | Finds R or Python | R or Python pre-installed | Internal tools for users who already have R or Python |
| `container` | Tauri + container config | Needs Docker or Podman | Docker or Podman | Complex system deps; reproducibility |

`shinylive` is the default when `runtime_strategy` is not set. See the
[Runtime Strategies
guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.html)
for the full decision matrix.

> **R apps on Linux:** the `bundled` and `auto-download` strategies rely
> on the [portable-r](https://github.com/portable-r) project, which
> currently publishes builds for macOS and Windows only. On Linux, use
> `shinylive`, `system` (the user has R installed), or `container`
> (Docker or Podman). Python apps work with all strategies on Linux via
> [python-build-standalone](https://github.com/astral-sh/python-build-standalone).

## Prerequisites

These are required on the **build machine** (where you run `export()`).
What end users need depends on the runtime strategy: nothing for
`shinylive`, `bundled`, or `auto-download`; R or Python pre-installed
for `system`; Docker or Podman for `container`.

- **R** (\>= 4.5.0)
- **Rust** (\>= 1.94.0) and **Cargo**: `install_rust()` installs them
  without admin rights, or install them with [rustup](https://rustup.rs)

Platform build tools:

| Platform | Requirement |
|----|----|
| macOS | Xcode Command Line Tools |
| Windows | Visual Studio Build Tools |
| Linux | A C compiler, WebKitGTK 4.1 and a few libraries. [Getting Started](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/getting-started.html) has the `apt` and `dnf` commands |

Run `sitrep_shinytauri()` before your first export. It checks everything
above and tells you what’s missing.

## Learn more

- [Getting
  Started](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/getting-started.html):
  step-by-step tutorial
- [Configuration
  Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.html):
  `_shinytauri.yml` reference
- [Runtime
  Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.html):
  bundled vs system vs auto-download vs container
- [Multi-App
  Suites](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/multi-app-suites.html):
  bundle multiple apps in one shell
- [Code
  Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.html):
  macOS GateKeeper and Windows SmartScreen
- [Automatic
  Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.html):
  new versions for installed apps
- [Building with GitHub
  Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.html):
  installers for every system
- [Security
  Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.html):
  what an app may do, and where secrets belong
- [Troubleshooting](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.html):
  common issues and fixes
- [Troubleshooting for App
  Users](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.html):
  for the people who use your app

## Acknowledgements

Turning Shiny apps into desktop apps is a problem many people have
attacked over the years. shinytauri stands on the shoulders of prior
packaging attempts, community tutorials, and the broader WebR / Pyodide
/ Electron / Tauri ecosystems. The list below credits the specific
projects whose approaches directly informed this one; we’re grateful to
the much larger community of contributors experimenting in this space.

shinytauri is a fork of
[shinyelectron](https://github.com/coatless-rpkg/shinyelectron) 0.3.0
(commit `afb9f1e`): the R side, the configuration and the runtime
strategies come from there, and the desktop shell is rebuilt on Tauri.

### Prior packaging attempts

- [electricShine](https://chasemc.github.io/electricShine/): R package
  that streamlines distributable Shiny Electron apps via its
  `electrify()` function; automates Windows builds.
- [Photon](https://github.com/COVAIL/photon): RStudio add-in that
  leverages Electron to build standalone Shiny apps for macOS and
  Windows by cloning an R-specific
  [`electron-quick-start`](https://github.com/COVAIL/electron-quick-start)
  repository and including portable R versions.
- [RInno](https://github.com/ficonsulting/RInno): standalone R
  application builder with Electron on Windows.
- [DesktopDeployR](https://github.com/wleepang/DesktopDeployR):
  alternative framework for deploying self-contained R-based
  applications with a portable R environment and private package
  library.

### Talks, tutorials, and templates

- **UseR! 2018**: [Shiny meets
  Electron](https://www.youtube.com/watch?v=ARrbbviGvjc) by @ksasso
  demonstrating how to convert Shiny apps into standalone desktop apps.
- **Developer tutorials**: step-by-step guides from
  [@lawalter](https://github.com/lawalter/r-shiny-electron-app) and
  [@dirkschumacher](https://github.com/dirkschumacher/r-shiny-electron)
  on practical integration.
- **Zarathu Corporation templates**: cross-platform deployment templates
  for [macOS
  ARM](https://github.com/zarathucorp/shiny-electron-template-m1) and
  [Windows](https://github.com/zarathucorp/shiny-electron-template-windows),
  summarized in this [R-bloggers
  post](https://www.r-bloggers.com/2023/03/creating-standalone-apps-from-shiny-with-electron-2023-macos-m1/).

### Upstream projects

- [Tauri](https://tauri.app/): the desktop framework and bundler that
  produces the platform installers.
- [shinylive](https://github.com/posit-dev/r-shinylive) (Posit) and
  [WebR](https://docs.r-wasm.org/webr/): R in WebAssembly, enabling
  browser-only Shiny apps.
- [py-shinylive](https://github.com/posit-dev/py-shinylive) and
  [Pyodide](https://pyodide.org/): the Python equivalents.
- [portable-r](https://github.com/portable-r): standalone R binaries
  used by the `bundled` and `auto-download` strategies.
- [python-build-standalone](https://github.com/astral-sh/python-build-standalone):
  standalone Python builds used by the Python strategies.

## License

AGPL (\>= 3)

## References

- [`electricShine` (R
  package)](https://chasemc.github.io/electricShine/)
- [`RInno` (R package)](https://github.com/ficonsulting/RInno)
- [`Photon` (RStudio Add-in)](https://github.com/COVAIL/photon)
- [`COVAIL`
  electron-quick-start](https://github.com/COVAIL/electron-quick-start)
- [`DesktopDeployR`
  (framework)](https://github.com/wleepang/DesktopDeployR)
- [Electron ShinyApp Deployment by
  @ksasso](https://github.com/ksasso/Electron_ShinyApp_Deployment)
- [How to Make an R Shiny Electron App by
  @lawalter](https://github.com/lawalter/r-shiny-electron-app)
- [R Shiny and Electron by
  @dirkschumacher](https://github.com/dirkschumacher/r-shiny-electron)
- [Creating Standalone Shiny Apps with Electron on macOS
  M1](https://github.com/zarathucorp/shiny-electron-template-m1)
- [Creating Standalone Shiny Apps with Electron on Windows by
  @jhk0530](https://github.com/zarathucorp/shiny-electron-template-windows)
- [Creating Standalone Apps from Shiny with Electron (R-bloggers) by
  @jhk0530](https://www.r-bloggers.com/2023/03/creating-standalone-apps-from-shiny-with-electron-2023-macos-m1/)
- [Shiny meets Electron (UseR! 2018
  talk)](https://www.youtube.com/watch?v=ARrbbviGvjc) ([slides and
  code](https://github.com/ksasso/useR_electron_meet_shiny/))
- [Tauri documentation](https://tauri.app/)
- [shinyelectron](https://github.com/coatless-rpkg/shinyelectron)
- [shinylive (R)](https://github.com/posit-dev/r-shinylive)
- [py-shinylive (Python)](https://github.com/posit-dev/py-shinylive)
- [WebR](https://docs.r-wasm.org/webr/)
- [Pyodide](https://pyodide.org/)
- [portable-r (macOS / Windows builds)](https://github.com/portable-r)
- [python-build-standalone](https://github.com/astral-sh/python-build-standalone)
