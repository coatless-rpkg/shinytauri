# Getting Started with shinytauri

shinytauri turns a Shiny app, written in R or Python, into a desktop
app. You get a file to give to other people. They open it like any other
program, and your app runs in its own window. They need no server and no
browser. With the default settings they need no R or Python either.

![Your Shiny app, app.R or app.py, goes through export() and becomes an
app file for each system: .dmg for macOS, .exe for Windows and .AppImage
for Linux.](../reference/figures/pipeline-overview.svg)![Your Shiny app,
app.R or app.py, goes through export() and becomes an app file for each
system: .dmg for macOS, .exe for Windows and .AppImage for
Linux.](../reference/figures/pipeline-overview-dark.svg)

One call to
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
makes an app file for the system that you are on.

The window comes from [Tauri](https://tauri.app/), which is written in
Rust. You do not write any Rust. You do need Rust on your computer,
because each app is compiled there.

Two limits to know before you start:

- **An app is built for the system you build it on.** Build on a Mac for
  macOS, on Windows for Windows, and on Linux for Linux.
- **An app is not signed unless you ask for it.** macOS and Windows warn
  people who open a copy they downloaded. See [Give the app to someone
  else](#give-the-app-to-someone-else).

## Install the package

shinytauri needs R 4.5.0 or newer. Install it from GitHub:

``` r

# install.packages("pak")
pak::pak("coatless-rpkg/shinytauri")
```

By default, shinytauri converts your app with shinylive, so install that
too. For R apps, install the R package:

``` r

install.packages("shinylive")
```

For Python apps, install the Python package from a terminal:

``` bash
pip install shinylive
```

## Set up the build tools

You need these on the computer where you build. The people who open your
app do not.

### 1. The tools of your system

These may ask for an administrator’s password.

| System | What to install |
|----|----|
| macOS | The Xcode Command Line Tools. Run `xcode-select --install` in a terminal. |
| Windows | The [Build Tools for Visual Studio](https://visualstudio.microsoft.com/downloads/), with the “Desktop development with C++” workload. Windows on ARM also needs clang. |
| Linux | A C compiler, WebKitGTK 4.1 and a few libraries. See the commands below. |

On Debian and Ubuntu:

``` bash
sudo apt install pkg-config build-essential libwebkit2gtk-4.1-dev \
  libdbus-1-dev librsvg2-dev file patchelf
```

On Fedora:

``` bash
sudo dnf install pkgconf-pkg-config gcc webkit2gtk4.1-devel \
  dbus-devel librsvg2-devel file patchelf
```

### 2. Rust and the Tauri CLI

Skip
[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
if you already have Rust 1.94.0 or newer.

``` r

library(shinytauri)

install_rust()
install_tauri_cli()
```

Neither needs admin rights, and neither changes your `PATH`.

- [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
  downloads Rust’s own installer, checks it against its published
  checksum, and puts Rust in shinytauri’s cache folder. This takes about
  450 MB. If you already use rustup, it adds the Rust version there
  instead.
- [`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md)
  downloads the Tauri CLI, the tool that builds the app, and checks it
  too. You can leave this step out:
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  installs the CLI when it is missing.

Rust’s installer ends by telling you to add Cargo to your `PATH`. You do
not have to. shinytauri finds its own copy.

### 3. Check the setup

[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
looks at an app and at your computer, and builds nothing. Try it on the
demo that comes with the package:

``` r

app_check(example_app("r"))        # an R app
app_check(example_app("python"))   # a Python app
```

Part of what it prints for the R demo on a Mac:

    ✔ App structure: 'app.R' found
    ✔ Rust: 1.100.1 (cargo 1.100.1, installed by shinytauri)
    ✔ Tauri CLI: 2.13.0
    ✔ Build tools: Xcode Command Line Tools
    ✔ shinylive R package: installed
    ✔ Dependencies: bslib, shiny

The last line says `Ready to build!` when nothing is missing. A line
with a red cross names a problem to fix first.

## Build the demo

``` r

export(
  appdir = example_app("r"),
  destdir = "my-first-app",
  app_name = "My First App"
)
```

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
converts the demo with shinylive, sets up a Tauri project, and compiles
it. Rust prints a lot while it works. Lines that start with `warning:`
do not stop the build. The output ends like this:

    ✔ Built the Tauri app: 'my-first-app/tauri-app/dist'
    ✔ Successfully exported Shiny application to Tauri!
    ℹ Output directory: 'my-first-app'

The first export is the slow one. It downloads shinylive’s files and
compiles Tauri. Later exports reuse both. On an Apple silicon Mac, the
first took about two minutes and the next 40 seconds. Other computers
can take several minutes.

For the Python demo, change one line:

``` r

export(
  appdir = example_app("python"),
  destdir = "my-first-python-app",
  app_name = "My First Python App"
)
```

[`available_examples()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/available_examples.md)
lists every demo.

## Find the app and open it

The finished app is in `tauri-app/dist`:

    my-first-app/
    ├── shinylive-app/                 your app, converted by shinylive
    └── tauri-app/                     the Tauri project
        └── dist/                      the finished app
            ├── My First App.app
            └── My First App_1.0.0_aarch64.dmg

What `dist` holds depends on your system:

| System | File | What it is |
|----|----|----|
| macOS | `My First App.app` | The app. Double-click it. |
| macOS | `My First App_1.0.0_aarch64.dmg` | A disk image that holds the app. Give this one to other people. |
| Windows | `My First App_1.0.0_x64-setup.exe` | An installer. Run it, then open the app from the Start menu. |
| Linux | `My First App_1.0.0_amd64.AppImage` | The app in one file. Make it executable with `chmod +x`, then run it. |

The file name holds the app’s name, its version and the type of
processor. The R demo’s disk image is about 60 MB, and the Python one’s
35 MB. Most of that is WebR or Pyodide, the copy of R or Python that
runs inside the window. The app takes some seconds to open, since R or
Python starts in the window each time.

While you work on an app, you can also run it from R:

``` r

run_tauri_app("my-first-app/tauri-app")
```

This prints the app’s log in the console, with the messages of your R or
Python code, and opens the developer tools. It returns when you close
the window. The first run compiles Tauri once more, with the developer
tools in it. Use `open_devtools = FALSE` to run without them.

## Give the app to someone else

Send the `.dmg`, the `-setup.exe` or the `.AppImage`. The other person
needs:

- **The same system and type of processor.** An app built on an Apple
  silicon Mac does not open on an Intel Mac. To build for Intel on that
  Mac, run `install_rust(arch = "x64")` once, then add `arch = "x64"` to
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md).
- **On a Mac, macOS 15 or newer.**
- **On Windows, WebView2,** which draws the window. The installer
  downloads it when it is missing.

With the default settings, that is all.

### Unsigned apps

Without a signature, the system warns them the first time. Your own copy
opens without a warning, because you did not download it.

- **Windows** shows “Windows protected your PC”. They choose **More
  info**, then **Run anyway**.

- **macOS** refuses to open the app. They copy it to Applications, try
  to open it, then go to **System Settings \> Privacy & Security** and
  choose **Open Anyway**. If macOS says that the app is damaged, they
  remove the download mark in a terminal:

  ``` bash
  xattr -dr com.apple.quarantine "/Applications/My First App.app"
  ```

These steps turn off a safety check for that app. People should only
follow them for an app from someone they trust. [Troubleshooting for App
Users](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.md)
is a page that you can send them.

With a certificate you can [sign the
app](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md).
If you have none, there is [another way to share a Shiny
app](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.html#without-a-certificate),
with Apptrope.

### Sign the app

For an app that you give to the public, get a certificate and sign it:

``` r

export("my-app", "my-app-desktop", sign = TRUE)
```

On a Mac, that also sends the app to Apple to be notarized, when you set
the credentials for it. [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)
says what you need on each system.

### Send out new versions

An app can update itself from GitHub Releases or from a web server. Turn
this on before you give out the first version, since an app that was
built without it has to be replaced by hand. [Automatic
Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)
shows how.

## Export your own app

Point `appdir` at the folder that holds your app. shinytauri finds the
language from the files in it: `app.R`, or `ui.R` and `server.R`, or
`app.py`.

``` r

app_check("my-app")
export(appdir = "my-app", destdir = "my-app-desktop")
```

A Python app lists its packages in a `requirements.txt` beside `app.py`.
shinytauri finds the packages of an R app in its code.

Without `app_name`, the app takes the name of its folder. The name is
also the window’s title. With a strategy that runs a Shiny server, the
title of your page takes its place. If `destdir` already exists,
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
stops. Add `overwrite = TRUE` to delete that folder and build again.

## Choose a strategy

The default strategy, `shinylive`, runs R or Python inside the window,
so it only works when your packages exist for WebR or Pyodide. If yours
do not, set `runtime_strategy` to `"bundled"` (R or Python goes inside
the app), `"auto-download"` (the app fetches it at first start),
`"system"` (the app uses the copy on the other person’s computer) or
`"container"` (the app runs in Docker or Podman). R apps cannot use
`"bundled"` or `"auto-download"` on Linux. [Runtime
Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md)
helps you choose.

On macOS 27 and newer, `shinylive` has some limits for R apps. The
window does not react while R computes, and
[`readline()`](https://rdrr.io/r/base/readline.html),
[`browser()`](https://rdrr.io/r/base/browser.html) and
`webr::eval_js(await = TRUE)` fail. A text file in UTF-16 that R
downloads arrives as UTF-8. If your R app computes for long, choose
another strategy. Python apps do not have these limits.

## Keep your settings in a file

Put your settings in a file named `_shinytauri.yml` in the app’s folder,
and you do not have to repeat them in every call.

``` r

init_config("my-app")
```

This writes a file with the main settings filled in and the others as
comments. If you prefer questions, `wizard("my-app")` asks them and
writes the file. A short one looks like this:

``` yaml
app:
  name: "Sales Dashboard"
  slug: "sales-dashboard"
  version: "1.0.0"

build:
  runtime_strategy: "shinylive"

window:
  width: 1200
  height: 800

icon: "icon.png"
```

- `name` is what people see.
- `slug` is how the system knows the app. Keep it the same once people
  use your app, even if the name changes.
- `icon` is a square PNG of 1024 by 1024 pixels or larger. Its path
  starts from the app’s folder.

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
reads the file by itself. An argument in the call wins over the file.
The [Configuration
Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md)
lists every setting.

## When something fails

**Before the build.** Run `app_check("my-app")` for one app, or
[`sitrep_shinytauri()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_shinytauri.md)
for a report on your whole computer. Both name what is missing.

**During the build.** Read the last lines. An error from shinytauri says
what went wrong and, where it can, the command that fixes it. A failed
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
deletes the folder it was writing, so you can fix the problem and run
the same call again. If the compiled files themselves seem broken,
`cache_clear("cargo-target")` removes them, and the next export compiles
everything again.

**When the app runs.** Choose **Help \> View Logs** in the app to open
its log folder. The logs are in `~/.shinytauri/apps/<slug>/logs/`, one
file for each day. Or run the app with
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
and read the log in the console.

The [Troubleshooting
Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md)
covers more errors. If yours is not there, [open an
issue](https://github.com/coatless-rpkg/shinytauri/issues) with the
output of
[`sitrep_shinytauri()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_shinytauri.md).
Remove anything private from it first, such as folder names.

## Where to go next

- [Configuration
  Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md):
  every setting in `_shinytauri.yml`
- [Runtime
  Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md):
  how R or Python reaches the people who use your app
- [Code
  Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md):
  apps that open without a warning
- [Automatic
  Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md):
  new versions for the people who have your app
- [Building with GitHub
  Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md):
  one push, and an app for each system
- [Security
  Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.md):
  what the app may do, and where passwords belong
- [Multi-App
  Suites](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/multi-app-suites.md):
  several apps in one window
- [Customizations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/customizations.md):
  colours, menus and startup screens
- [Troubleshooting](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md):
  common errors and how to fix them
