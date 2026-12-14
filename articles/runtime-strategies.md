# Runtime Strategies

The runtime strategy decides what runs your Shiny app behind the window,
and how it reaches the user’s computer. There are five. The right one
depends on your users, on the packages your app needs, and on whether
there is a network the first time the app opens.

All five work for R and Python apps, with one exception: R apps cannot
use `bundled` or `auto-download` on Linux. `shinylive` is the default
when you set none.

Set the strategy with the `runtime_strategy` argument of
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
or with `build.runtime_strategy` in `_shinytauri.yml`. The argument
wins, so `runtime_strategy = "bundled"` applies whatever the file says.

In a multi-app suite each app may set its own `runtime_strategy`, with
one rule: each language uses a single native strategy across the suite.
See the [Multi-App
Suites](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/multi-app-suites.md)
guide.

## Picking a strategy

Start with what each strategy puts in the app and what happens at the
first launch.

![The installer's size for each strategy, for small demo apps on macOS.
shinylive: 60 MB with R and 35 MB with Python, which are inside the app,
made for the browser. bundled: 107 MB with R or with Python, inside the
app with your packages. auto-download: 5 MB, then the app downloads R or
Python, once. system: 5 MB, then the app uses the R or Python already
there. container: 5 MB, then R or Python runs in Docker or
Podman.](../reference/figures/strategy-comparison.svg)![The installer's
size for each strategy, for small demo apps on macOS. shinylive: 60 MB
with R and 35 MB with Python, which are inside the app, made for the
browser. bundled: 107 MB with R or with Python, inside the app with your
packages. auto-download: 5 MB, then the app downloads R or Python, once.
system: 5 MB, then the app uses the R or Python already there.
container: 5 MB, then R or Python runs in Docker or
Podman.](../reference/figures/strategy-comparison-dark.svg)

What each strategy puts into the installer, and what the app still needs
after that.

The decision tree asks one question at a time: packages, users, system
libraries, network.

![Four questions down a line. Do all your packages run in the browser?
Yes leads to shinylive, the default. If not: does everyone have R or
Python already? Yes leads to system, the smallest app. If not: does it
need system libraries or drivers? Yes leads to container, which needs
Docker or Podman. If not: is there internet the first time it opens? Yes
leads to auto-download, a small installer, and no leads to bundled, with
everything inside.](../reference/figures/runtime-decision.svg)![Four
questions down a line. Do all your packages run in the browser? Yes
leads to shinylive, the default. If not: does everyone have R or Python
already? Yes leads to system, the smallest app. If not: does it need
system libraries or drivers? Yes leads to container, which needs Docker
or Podman. If not: is there internet the first time it opens? Yes leads
to auto-download, a small installer, and no leads to bundled, with
everything inside.](../reference/figures/runtime-decision-dark.svg)

Four questions that lead to a strategy.

The table compares the strategies on what usually decides.

|  | `shinylive` | `system` | `bundled` | `auto-download` | `container` |
|----|----|----|----|----|----|
| **The user needs** | Nothing | R or Python | Nothing | A network at the first launch | Docker or Podman |
| **First launch** | Nothing to download | Installs missing packages | Nothing to download | Downloads R or Python, installs packages | Pulls or builds an image |
| **Works offline** | Yes | Once the packages are there | Yes | After the first launch | Once the image is there |
| **R packages** | Those that WebR has | Any that installs on the user’s computer | Any that installs at the build | Any that installs on the user’s computer | Any that installs in the image |
| **Python packages** | Those that Pyodide has, and pure Python ones | Those with a wheel | Those with a wheel | Those with a wheel | Any that installs in the image |
| **Where packages go** | In the app | R: R’s default library. Python: a virtual environment per app | In the app | As for `system` | In the image, or the container |
| **R apps on Linux** | Yes | Yes | No | No | Yes |
| **Python apps on Linux** | Yes | Yes | Yes | Yes | Yes |

### Size, start and memory

These were measured on macOS 27.2 with Apple silicon. “First plot” is
the time from opening the app until its first plot shows, the median of
5 cold starts. The number in parentheses is shinyelectron’s, which wraps
apps in Electron. A dash means not measured. Windows and Linux were not
measured.

| App                          | First plot    | Memory          | Installer       |
|------------------------------|---------------|-----------------|-----------------|
| R, `shinylive`               | 7.7 s (5.4 s) | 538 MB (774 MB) | 60 MB (174 MB)  |
| Python, `shinylive`          | 4.4 s (4.9 s) | 520 MB (628 MB) | 35 MB (150 MB)  |
| R, `system`                  | 1.9 s (2.0 s) | 334 MB (355 MB) | 5 MB (120 MB)   |
| R, `bundled`                 | \-            | \-              | 107 MB (227 MB) |
| Python, `bundled`            | \-            | \-              | 107 MB          |
| `auto-download`, `container` | \-            | \-              | 5 MB            |

An R app under `shinylive` starts slower here than in shinyelectron. The
app’s window is macOS’s own web view, which runs WebAssembly more slowly
than the Chromium that Electron brings. With a real R the same app
starts faster, as the row for `system` shows. A `bundled` app runs a
real R too, but its start was not measured.

## Shinylive strategy

Shinylive runs your app as WebAssembly inside the window: WebR for R,
Pyodide for Python. No R or Python process starts, and the user installs
nothing.

![What people see with shinylive, every time: the startup screen with
your logo and name, a ring of hexagons while R or Python loads in the
window, and your
app.](../reference/figures/strategy-shinylive.svg)![What people see with
shinylive, every time: the startup screen with your logo and name, a
ring of hexagons while R or Python loads in the window, and your
app.](../reference/figures/strategy-shinylive-dark.svg)

What people see with `shinylive`: the same three screens every time.

`shinylive` is the default, so a call without a strategy uses it.

``` r

# my-app holds app.R, my-py-app holds app.py
export("my-app", "output")
export("my-py-app", "output-py")

# The same, with everything named
export("my-app", "output", app_type = "r-shiny", runtime_strategy = "shinylive")
export("my-py-app", "output-py", app_type = "py-shiny", runtime_strategy = "shinylive")
```

### The export flow

1.  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    converts your app to static files: with the shinylive R package for
    an R app, and with the `shinylive` command of the Python package for
    a Python app. The packages that an R app uses must be installed on
    your computer.
2.  The app holds those files. While it runs, a small file server inside
    it offers them on `127.0.0.1`, at a port the system picks, with the
    headers (COOP and COEP) that a browser wants before a page may share
    memory between threads.
3.  WebR or Pyodide starts in the window and runs your code.

### Tradeoffs

WebR or Pyodide has to load at every launch, 4 to 8 seconds in the table
above. Packages are the other limit. An R package needs a WebAssembly
build in WebR’s repository. A Python package has to be part of Pyodide,
or be pure Python: one that `requirements.txt` names and Pyodide lacks
is downloaded from PyPI at every launch, so that app needs a network.

In exchange there is nothing to install, no process to clean up, and the
app works the same way on all three systems apart from the web view.
From macOS 27 on, R apps have limits of their own: the window does not
react while R computes, and
[`readline()`](https://rdrr.io/r/base/readline.html),
[`browser()`](https://rdrr.io/r/base/browser.html) and
`webr::eval_js(await = TRUE)` fail. Python apps have none of these
limits.

Start here when your packages allow it, and move to another strategy
when one of them does not run in WebR or Pyodide.

## System strategy

The system strategy uses the R or Python that is already on the user’s
computer.

![What people see with system, for an R app. The first time: the startup
screen, Looking for R on the computer, Installing bslib if packages are
missing, Starting R Shiny server, and your app. After that no packages
are installed.](../reference/figures/strategy-system.svg)![What people
see with system, for an R app. The first time: the startup screen,
Looking for R on the computer, Installing bslib if packages are missing,
Starting R Shiny server, and your app. After that no packages are
installed.](../reference/figures/strategy-system-dark.svg)

What people see with `system`. Packages are installed only when some are
missing.

``` r

export("my-app", "output", runtime_strategy = "system")        # app.R
export("my-py-app", "output-py", runtime_strategy = "system")  # app.py
```

### The launch flow

1.  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    puts your app’s files in the app, with the list of its packages. No
    R or Python goes with them.
2.  At launch the app looks for `Rscript`, or for `python3` or `python`,
    on the `PATH` and then in the usual places: `Program Files` on
    Windows, the R and Python frameworks and Homebrew on macOS,
    `/opt/R`, `/usr/bin` and `/usr/local/bin` on Linux.
3.  It checks the version. R has to be 4.4.0 or newer, and Python 3.9 or
    newer. An older one ends the start with a message that names the
    version found and the version needed.
4.  It installs the app’s packages that are missing: for R into R’s
    default library, into the user’s personal one where that is
    read-only, or into the one that `dependencies.r.lib_path` names, and
    for Python into a virtual environment of the app’s own,
    `~/.shinytauri/venvs/<slug>`. Python packages are installed from
    wheels only.
5.  It starts your app on `127.0.0.1` and shows it in the window.

The version limit is for your users. Your own computer, where you run
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
needs R 4.5.0 or newer, for a Python app too. The app never loads
shinytauri.

With `lifecycle.prompt_before_install` the app asks before it installs
packages, and with `lifecycle.prompt_runtime_version` it lets the user
choose among several R or Python versions. See
[Customizations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/customizations.md).

### Tradeoffs

The installer is as small as it gets, and the app uses the R or Python
that its user maintains.

The user must have one, and each user may have another version of R,
Python and your packages. Use `system` for colleagues who already work
in R or Python, and to try your app while you write it.

## Bundled strategy

A bundled app holds a portable R or Python with all the app’s packages.
The user needs nothing else, and no network.

![What people see with bundled, every time, for an R app: the startup
screen with your logo and name, the message Starting R Shiny server
while the R inside the app starts, and your
app.](../reference/figures/strategy-bundled.svg)![What people see with
bundled, every time, for an R app: the startup screen with your logo and
name, the message Starting R Shiny server while the R inside the app
starts, and your app.](../reference/figures/strategy-bundled-dark.svg)

What people see with `bundled`: the same three screens every time.

``` r

export("my-app", "output", runtime_strategy = "bundled")        # app.R
export("my-py-app", "output-py", runtime_strategy = "bundled")  # app.py
```

### The build flow

1.  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    downloads a portable R or Python, or takes it from shinytauri’s
    cache, and copies it into the app.
2.  It installs your app’s packages into that copy. Python packages are
    installed from wheels only, so a package that PyPI offers only as
    source code stops the build.
3.  For R it then removes the packages’ tests and R’s own tests, manuals
    and news, to make the installer smaller.
    `dependencies.r.prune: false` keeps them. See [Pruning the bundled R
    runtime](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.html#pruning-the-bundled-r-runtime).
4.  At launch the app starts its own R or Python and no other.

### Local R packages

An R app can use packages that are in no repository, such as your own.
List their source folders or `.tar.gz` files under
`dependencies.r.local_packages`. Only the bundled strategy supports
this. See [Local R
packages](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.html#local-r-packages)
for the rules.

There is no such setting for Python apps.

### Tradeoffs

The app works offline from the first launch with every package that can
be installed for it, and each user runs the versions that you tested.
The installer is larger, and
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
takes longer, as it downloads the runtime and installs the packages.

Portable R has no Linux build, so an R app for Linux uses `shinylive`,
`system` or `container`. Python apps can be bundled on all three
systems.

Use `bundled` for an app that you give to the public, or wherever you
cannot count on a network at the first launch.

## Auto-download strategy

An auto-download app holds no R or Python, but the address of one. It
downloads it at the first launch and keeps it.

![What people see with auto-download, for a Python app. The first time:
the startup screen, Downloading Python runtime with a percentage,
Installing numpy, 1 of 2 packages, Starting Python Shiny server, and
your app. After that the download and the packages are
skipped.](../reference/figures/strategy-auto-download.svg)![What people
see with auto-download, for a Python app. The first time: the startup
screen, Downloading Python runtime with a percentage, Installing numpy,
1 of 2 packages, Starting Python Shiny server, and your app. After that
the download and the packages are
skipped.](../reference/figures/strategy-auto-download-dark.svg)

What people see with `auto-download`. The download and the packages come
only the first time.

``` r

export("my-app", "output", runtime_strategy = "auto-download")        # app.R
export("my-py-app", "output-py", runtime_strategy = "auto-download")  # app.py
```

### The launch flow

1.  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    writes the address of the portable R or Python into the app, with
    its SHA-256 checksum when the publisher gives one.
2.  At the first launch the app looks for that version in
    `~/.shinytauri/runtimes/`. If it is not there, the app downloads it,
    compares the checksum and unpacks it. The startup screen shows the
    progress.
3.  It installs the app’s packages, as the system strategy does: for R
    into R’s default library, or the one that `dependencies.r.lib_path`
    names, and for Python into a virtual environment of the app’s own.
4.  Later launches use what is there.

Portable R comes from the portable-r project and portable Python from
python-build-standalone, the same builds that `bundled` uses. See
[Security
Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.html#downloads)
for how a download is checked.

### Tradeoffs

The installer stays small, the app runs on a real R or Python, and the
user installs nothing. Apps that use the same version of R or Python
share one download.

The price is the first launch, which needs a network and waits for the
download and the packages. Without a network the app says so and stops.
R apps have the same limit on Linux as with `bundled`.

Use it when the size of the download matters and your users are online
the first time they open the app.

## Container strategy

A container app runs inside Docker or Podman, and the window shows the
Shiny server in the container.

![What people see with container, for a Python app. The first time: the
startup screen, Building container image with its step, Starting
container, Installing Python package dependencies, and your app. After
that the image is there already. An R app has its packages in the image,
so it does not install
them.](../reference/figures/strategy-container.svg)![What people see
with container, for a Python app. The first time: the startup screen,
Building container image with its step, Starting container, Installing
Python package dependencies, and your app. After that the image is there
already. An R app has its packages in the image, so it does not install
them.](../reference/figures/strategy-container-dark.svg)

What people see with `container`. The image is built only the first
time.

``` r

export("my-app", "output", runtime_strategy = "container")        # app.R
export("my-py-app", "output-py", runtime_strategy = "container")  # app.py
```

Without further settings the app builds its own image at the first
launch. To use an image that you publish, name it in `_shinytauri.yml`:

``` yaml
build:
  runtime_strategy: "container"

container:
  engine: "docker"       # or "podman"
  image: "my-org/my-app"
  tag: "latest"
  pull_on_start: true
```

### The launch flow

1.  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    puts your app’s files in the app, with the container settings and,
    without `container.image`, a Dockerfile.
2.  At launch the app finds the engine that `container.engine` names,
    and checks that it answers.
3.  It pulls your image, or builds the app’s own image the first time.
4.  It starts a container with a copy of the app’s files in it, and
    shows the server in the window.
5.  When the app quits, it stops and removes the container. The image
    stays.

The [Container
Strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/container-strategy.md)
guide has the details.

### Tradeoffs

A container brings a whole system along, so it suits apps that need
system libraries which are hard to bundle: database drivers, geospatial
tools, C libraries. Every user runs the same image.

The user has to install Docker or Podman and have it running, the first
launch waits for the image, and images take 1 to 2 GB each. Docker
Desktop needs a paid subscription in larger organizations.

## Platform considerations

### Portable runtime coverage

Portable R comes from the [portable-r](https://github.com/portable-r)
project, with builds for macOS and Windows, on x64 and arm64. Portable
Python comes from
[python-build-standalone](https://github.com/astral-sh/python-build-standalone),
with builds for macOS, Windows and Linux.

### Cross-platform builds

Tauri builds an app only for the system it runs on, whatever the
strategy. A Mac builds macOS apps, a Windows computer Windows apps, and
a Linux computer Linux apps.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
stops when `platform` names another system. To release for several
systems, build on each: the [GitHub
Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
article shows how to do that without owning the computers.

On one system you can build for more than one architecture, except with
`bundled` and `auto-download`, which hold or name the R or Python of one
architecture. Export those once for each.

### macOS code signing

Apple wants every program and library inside a signed app to be signed.
With `sign = TRUE` and the `bundled` strategy, shinytauri signs the
bundled R or Python too. An `auto-download` app fetches its R or Python
after the signing, so that copy keeps the signatures of its publisher.
See [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md).

## Next steps

- **[Container
  Strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/container-strategy.md)**:
  Docker and Podman setup, your own Dockerfiles, problems per system.
- **[Code Signing and
  Distribution](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)**:
  certificates, notarization, and what your users see.
- **[Security
  Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.md)**:
  what the app’s page may do, how downloads are checked, where secrets
  belong.
