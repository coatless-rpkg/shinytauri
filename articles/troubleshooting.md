# Troubleshooting Guide

This guide is for people who build apps with shinytauri. If someone gave
you an app and it does not work, read [Troubleshooting for App
Users](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.md).

Problems come in three phases: before the build, during
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
and when the app runs.

![The place to look for a problem at each stage. Before the build,
sitrep_shinytauri() and app_check() find missing Rust, build tools, or R
and Python packages. During export(), the last lines of the output say
that packages were not installed or the Tauri build failed. In the
running app, Help, View Logs or run_tauri_app() shows the reason for a
failed start, a crash or a missing
package.](../reference/figures/troubleshooting-phases.svg)![The place to
look for a problem at each stage. Before the build, sitrep_shinytauri()
and app_check() find missing Rust, build tools, or R and Python
packages. During export(), the last lines of the output say that
packages were not installed or the Tauri build failed. In the running
app, Help, View Logs or run_tauri_app() shows the reason for a failed
start, a crash or a missing
package.](../reference/figures/troubleshooting-phases-dark.svg)

Three stages of an app, and the place to look for a problem in each.

## Start with a full report

[`sitrep_shinytauri()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_shinytauri.md)
looks at your computer and builds nothing.

``` r

sitrep_shinytauri()
```

On a Mac that is ready it prints, shortened here:

    ── System Requirements Report ──
    ✔ Platform: mac
    ✔ Architecture: arm64
    ✔ R: v4.6.2

    ── Rust and Tauri CLI ──
    ✔ Rust: 1.100.1 (cargo 1.100.1, installed by shinytauri)
    ℹ Rust targets: aarch64-apple-darwin
    ✔ Tauri CLI: 2.13.0

    ── Python ──
    ✔ Python 3.14.10
    ✔ Python shinylive: 0.8.6 (ready)
    ℹ Python shiny: not usable
    ℹ   Install with: `pip install shiny`

    ── Container Engine ──
    ℹ docker: installed, not running

    ── Build Tools Report ──
    ✔ Xcode Command Line Tools: Found

    ── Project Report ──
    ℹ No exported project here. To check one, name its 'tauri-app' folder in `project_dir`.

    ── Overall Summary ──
    ✔ All systems ready! You should be able to build Tauri apps successfully

A red cross or a yellow `!` is a problem for a build. A blue `ℹ` is a
note: the `shiny` Python package and Docker matter only to the apps that
use them. When something is wrong, the report ends with a list of what
to do.

[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
looks at one app as well as at your computer, and names what would stop
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md):

``` r

app_check("my-app")        # app.R, or ui.R and server.R
app_check("my-py-app")     # app.py
```

## Targeted diagnostics

Each part of the report is a function of its own.

| Function | Checks |
|----|----|
| [`sitrep_tauri_system()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_system.md) | R, Rust, the Tauri CLI, Python with its `shinylive` and `shiny` packages, Docker and Podman, and what is in the cache |
| [`sitrep_tauri_dependencies()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_dependencies.md) | The R packages that shinytauri uses |
| [`sitrep_tauri_build_tools()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_build_tools.md) | The compiler and the libraries of your system |
| `sitrep_tauri_project("my-export/tauri-app")` | An exported project: its settings, app files, bundled runtime and links |

## Reading sitrep results in code

Each function returns its results invisibly, with the problems in
`issues` and the fixes in `recommendations`. Use them in a script or in
CI:

``` r

results <- sitrep_shinytauri(verbose = FALSE)

if (length(results$system$issues) > 0) {
  print(results$system$issues)
  print(results$system$recommendations)
}

results$system$rust$installed
results$system$rust$version
```

[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
returns a list with `pass`, `errors`, `warnings` and `info`.

## Before the build

| Message | Solution |
|----|----|
| `Rust is required but not found` | Run [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md). It needs no admin rights |
| `Rust <version> is too old; 1.94.0 or newer is required` | Run [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md), or `rustup update` when you use rustup |
| `Rust toolchain "<version>", set by rust.version, is not installed` | Run `install_rust(version = "<version>")`, or remove `rust.version` from `_shinytauri.yml` |
| `The Rust target "x86_64-apple-darwin" is not installed` | You build for another type of processor. Run the command that the message gives, such as `install_rust(arch = "x64")` |
| `Tauri CLI: not installed` | Nothing: [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md) installs it. [`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md) does it now |
| `Xcode Command Line Tools are required but not found` | Run `xcode-select --install` in a terminal |
| `The Microsoft C++ Build Tools are required but not found` | Install the [Build Tools for Visual Studio](https://visualstudio.microsoft.com/downloads/) with the “Desktop development with C++” workload |
| `clang is required to build for Windows on ARM64 but was not found` | Add the folder `VC\Tools\Llvm\x64\bin` of Visual Studio to `PATH`, or install LLVM |
| `Building on Linux needs packages that are missing: <names>` | Run the `apt` or `dnf` command that the message gives |

### Missing R packages

`✖ fs: Not installed` names a package that shinytauri needs: install it
with `install.packages("fs")`. An R app also needs the renv package,
which finds the packages that your code uses, and with the `shinylive`
strategy the shinylive package. Installing shinylive brings both:

``` r

install.packages("shinylive")
```

### Python not found

Python on your computer is needed to export a Python app with the
`shinylive` strategy. shinytauri looks for `python3` and `python` on the
`PATH`.

1.  Install Python from <https://www.python.org/downloads/>. On Windows,
    tick “Add python.exe to PATH”.

2.  Restart R, and check that it is found:

    ``` r

    Sys.which(c("python3", "python"))
    ```

### Python `shinylive` CLI not working

    The shinylive Python package CLI is required for the shinylive strategy with Python apps

Install the package with `pip install shinylive`. If it is installed and
the message says that the `shinylive` command is not on `PATH`, pip put
it in a folder that R does not search. Ask Python for that folder, add
it to `PATH`, and restart R:

``` bash
python -c "import sysconfig; print(sysconfig.get_path('scripts'))"
shinylive --version
```

On Windows, pip often uses `%APPDATA%\Python\Python3XX\Scripts`.

### Docker or Podman not found

Only apps with the `container` strategy need an engine, and only on the
computer where they run. On yours, a missing engine gives a warning and
the export goes on. To try such an app, install [Docker
Desktop](https://docs.docker.com/get-started/get-docker/) or
[Podman](https://podman.io/getting-started/installation) and start it.
See [Container
Strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/container-strategy.md).

## During the build

Read the last lines of the output. An
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
that fails deletes the folder that it made, so you can fix the problem
and run the same call again.

### The first export is slow, or fails without a network

The first export downloads shinylive’s files, or a portable R or Python,
and the Rust libraries that Tauri needs, and compiles them. Later
exports reuse all of that. On Windows the first build also downloads the
program that makes the installer.

### `Cannot build the "win" target on "mac"`

Tauri builds an app only for the system it runs on. Remove the other
systems from `build.platforms`, or build there: [GitHub
Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
gives you a computer of each kind.

### `Destination directory already exists`

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
does not write into a folder that exists. Choose another `destdir`, or
add `overwrite = TRUE`, which deletes the folder first.

### A package is missing

| Message | App | Solution |
|----|----|----|
| `Cannot convert to shinylive: required packages are not installed.` | R, `shinylive` | Run the [`install.packages()`](https://rdrr.io/r/utils/install.packages.html) call in the message. The packages have to be on your computer too |
| `Failed to install bundled R packages: <names>` | R, `bundled` | Read R’s own error below the message. A package from neither CRAN nor Bioconductor goes into `dependencies.r.repos` or [`local_packages`](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.html#local-r-packages) |
| `Failed to install some Python packages for the bundled runtime.` | Python, `bundled` | Read pip’s error. Only wheels are installed, so a package without a wheel for this Python and system cannot go in. Correct the version in `requirements.txt` |
| `R apps cannot use the bundled strategy on Linux` | R, `bundled` or `auto-download` | Use `shinylive`, `system` or `container` there |

`app_dependencies("my-app")` lists what shinytauri found in an app.

### A bundled R app stops on links that point nowhere

On a Mac, the portable R holds links into the R that CRAN’s installer
sets up. If you have no such R, for example because yours comes from
Homebrew, the build stops and lists them. Install R from
[CRAN](https://cran.r-project.org/bin/macosx/) and build again.

A message about links in your own app’s folder means that the folder
holds a link to another folder or to nothing. Replace it with the files
themselves.

### The Tauri build fails

    `cargo-tauri build ...` failed with exit status 1.

The reason is above this line, usually after the word `error`. Lines
that start with `warning:` do not stop a build.

- **The disk is full.** The compiled files can take several gigabytes.
  [`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
  shows how much the cache holds.
- **The compiled files are broken**, for example after a build that was
  cut short. `cache_clear("cargo-target")` removes them, and the next
  export compiles everything again.
- **On Windows, the app is still open.** Windows does not let a build
  replace a program that runs. Close the app and build again.
- **An `msi` fails.** It needs the optional Windows feature VBSCRIPT,
  and it holds only characters of Western European languages. The `.exe`
  installer has neither limit.

On Windows a build also stops, before anything compiles, when a file in
the app’s resources would have a path of 260 characters or more. The
installer cannot open such a file. A bundled Python holds files 145
characters deep, so a folder whose path is longer than about 100
characters is enough. The message says how long the folder’s path may
be. Export to a folder with a shorter path, such as `C:\apps\myapp`.

### Signing or updates stop the build

The settings are checked before anything is converted, and the keys and
passwords before anything is compiled. The message names the setting or
the variable. See [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.html#signing-errors)
and [Automatic
Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.html#troubleshooting).

## In the running app

Two places show what an app does:

- **The log.** Choose Help \> View Logs in the app, or open
  `~/.shinytauri/apps/<slug>/logs/`. There is one file for each day.
- **The console.** `run_tauri_app("my-export/tauri-app")` runs the app
  from R, prints its log, and opens the developer tools, where the
  page’s own errors are.

### The app works in R or Python but not as a desktop app

The error screen says **Application crashed** or **Failed to start**,
and **Show details** holds the last lines that R or Python printed. The
log holds them too, under `R output:` or `Python output:`. The usual
reason is a package that shinytauri did not find in your code:

    Error in library(DT) : there is no package called 'DT'
    ModuleNotFoundError: No module named 'pandas'

shinytauri finds the packages of an R app in its code, such as
[`library(DT)`](https://github.com/rstudio/DT) and `DT::datatable()`.
For a Python app it reads `requirements.txt`, or else `pyproject.toml`,
and never the `import` lines. Add what is missing to that file, or name
it in `_shinytauri.yml`:

``` yaml
dependencies:
  extra_packages: ["DT"]   # or, for a Python app, ["pandas"]
```

Other reasons are a file that is outside the app’s folder, and a path
that starts from your own working directory. Only the app’s folder goes
into the app.

[Troubleshooting for App
Users](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.md)
lists the messages of the error screen one by one.

### A `shinylive` app behaves differently

WebR and Pyodide run inside the window, so the app cannot start
programs, reach a database directly, or read the user’s files other than
by upload. If your app does that, choose another
[strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md).

From macOS 27 on, R runs on the page’s own thread there. The window does
not react while R computes, and
[`readline()`](https://rdrr.io/r/base/readline.html),
[`browser()`](https://rdrr.io/r/base/browser.html) and
`webr::eval_js(await = TRUE)` fail. A UTF-16 text file that R downloads
arrives as UTF-8. Python apps have none of these limits.

### R or Python is not found

A `system` app looks on the `PATH` and then in the usual places, so on
Windows R need not be on the `PATH`. If it is installed somewhere else,
add it to `PATH`, or use `bundled` or `auto-download`, which need
nothing on the user’s computer.

### The window stopped unexpectedly

The process that draws the window ended, often because the page ran out
of memory. The server usually keeps running, and Retry shows the app
again. The log has the line `[renderer] process gone: <reason>`; on
macOS the system gives no reason, so it reads `unknown`. If it happens
again and again, the page draws too much at once, such as a very large
table.

### The app feels slow

Help \> Resource Usage shows the processor and memory use of the window
and of the R or Python server or container. A busy **App window** points
at the page, and a busy server row at your R or Python code. 100 % is
one full core. A `shinylive` app has no server row, as its code runs in
the window.

An app goes on working while its window is hidden, so a timer in your
code goes on using the processor and the battery there.

### Links

Links to other sites, and `mailto:` addresses, open in the user’s
browser or mail program. Every other scheme, such as `tel:` or `myapp:`,
is blocked, with a line in the log. To show another site inside the app,
embed it in an `<iframe>`.

### macOS or Windows blocks the app

Apps that are not signed get a warning when they are downloaded. Sign
them: see [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md).
What your users can do is in [Your computer blocked the
app](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.html#your-computer-blocked-the-app).

### The app does not open on an older Mac

Apps need macOS 15 or newer.

## Clear the cache

shinytauri keeps what it downloads and compiles in one folder: portable
R and Python, Rust, the Tauri CLI, and the compiled files.

``` r

cache_info()                  # what is there, and how large
cache_dir()                   # where it is

cache_clear("cargo-target")   # the compiled files
cache_clear("python")         # or "r", "rust", "tauri-cli"
cache_clear("all")
```

The next export downloads or compiles again what it needs. After
clearing `"rust"`, run
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
again if that is where your Rust came from.

This is the cache of your computer. Apps keep their own files in
`~/.shinytauri` on the computer where they run.

## Debugging a packaged app

With `SHINYTAURI_DEBUG` set to `1`, an app prints more to the console:
where it looked for R or Python, the command that starts the server, and
what the packages did. These lines go to the console only, not into the
log file.

``` r

Sys.setenv(SHINYTAURI_DEBUG = "1")
run_tauri_app("my-export/tauri-app")
Sys.unsetenv("SHINYTAURI_DEBUG")
```

On macOS and Linux you can also start the app itself from a terminal:

``` bash
SHINYTAURI_DEBUG=1 "/Applications/My App.app/Contents/MacOS/my-app"
SHINYTAURI_DEBUG=1 "./My App_1.0.0_amd64.AppImage"
```

On Windows an installed app has no console, so use
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
there.

An installed app has no developer tools. `menu.show_dev_tools: true`
builds an app that has them; do not give such an app to your users.

## Coming from shinyelectron

- **The configuration file has another name.** shinytauri reads
  `_shinytauri.yml` only. When it finds `_shinyelectron.yml` and no
  `_shinytauri.yml`, it warns and uses the defaults. Rename the file.
- **shinylive is a strategy, not an app type.**
  `app_type = "r-shinylive"` and `"py-shinylive"` still work, with a
  warning. Write `app_type = "r-shiny"` or `"py-shiny"` with
  `runtime_strategy = "shinylive"`, and do the same with `build.type` in
  the file.

## Getting help

1.  Check that the app runs on its own, with `shiny::runApp("my-app")`
    or `shiny run my-py-app/app.py`.
2.  Look for the message in this guide and in the log.
3.  Open an issue at
    <https://github.com/coatless-rpkg/shinytauri/issues> with the
    message, the output of
    [`sitrep_shinytauri()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_shinytauri.md),
    and what
    [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
    says of your app. Remove anything private first, such as folder
    names.

## Next steps

- **[Getting
  Started](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/getting-started.md)**:
  from an app to an installer, step by step.
- **[Configuration](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md)**:
  every setting in `_shinytauri.yml`.
- **[Troubleshooting for App
  Users](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.md)**:
  the screens and messages that your users see.
