# Configuration Guide

A `_shinytauri.yml` file keeps your build settings next to your app.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
reads it automatically, so the function call stays short and the details
live in version control where the rest of the project already does.

![The sections of \_shinytauri.yml and the parts of the app they change.
App contents, drawn as a parcel: dependencies are the packages, build is
R or Python and the systems, app is the name and version on the label,
icon and icons the picture on it, apps several apps in one, container
the image to run in, rust the compiler, signing the seal, and installer
the kinds of file. On screen, drawn as a monitor: menu is the menu bar,
splash the first screen, preloader the progress screen, lifecycle the
prompts and time limits, tray the icon beside the clock, window the
size, updates the offer of a new version, logging the log files, and
server the port.](../reference/figures/config-overview.svg)![The
sections of \_shinytauri.yml and the parts of the app they change. App
contents, drawn as a parcel: dependencies are the packages, build is R
or Python and the systems, app is the name and version on the label,
icon and icons the picture on it, apps several apps in one, container
the image to run in, rust the compiler, signing the seal, and installer
the kinds of file. On screen, drawn as a monitor: menu is the menu bar,
splash the first screen, preloader the progress screen, lifecycle the
prompts and time limits, tray the icon beside the clock, window the
size, updates the offer of a new version, logging the log files, and
server the port.](../reference/figures/config-overview-dark.svg)

The sections of `_shinytauri.yml` and the parts of the app they change.

## Benefits

Compare a fully specified call:

``` r

export(
  appdir = "my-app",
  destdir = "output",
  app_name = "My Application",
  app_type = "r-shiny",
  runtime_strategy = "shinylive",
  platform = "mac",
  arch = "arm64",
  icon = "icons/icon.png"
)
```

With the same build driven by config:

``` r

export(appdir = "my-app", destdir = "output")
```

A config file pulls double duty. It is a set of arguments to
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
but it is also a short document telling anyone who clones the repo how
the app is meant to be built.

## Getting a config file in place

The config file must be named `_shinytauri.yml` and live at the root of
your app directory:

    my-shiny-app/
    ├── _shinytauri.yml       # Configuration file
    ├── app.R                 # Your Shiny app
    └── ...

Generate a starter template with
[`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md):

``` r

init_config("path/to/my-app")
```

    ✔ Created configuration file: path/to/my-app/_shinytauri.yml
    ℹ Edit this file to customize your Tauri app settings

The generated file carries the documented defaults you can edit in
place. For most projects, the only settings you need are the app name
and its slug, which
[`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md)
writes for you:

``` yaml
app:
  name: "My App"
  slug: "my-app"
```

Everything else is filled in by defaults described below.

## Complete reference

Every available option, annotated. Each section is covered in more
detail further down.

``` yaml
# shinytauri configuration file
# Documentation: https://r-pkg.thecoatlessprofessor.com/shinytauri/

app:
  name: "My Application"     # Display name: About dialog, startup screen, app and installer names
  slug: "my-application"     # Identity: app ID, user data, file names, container image
  version: "1.0.0"           # Application version, such as 1.2.0 or 1.0.0-beta.1
  description: "Quarterly sales explorer"   # About dialog and installer metadata
  author: "Jane Doe <jane@example.org>"     # Or a map with name, email, and url
  homepage: "https://example.org/sales"     # http:// or https:// only
  copyright: "Copyright 2026 Example Inc."  # About dialog and installer metadata

logging:
  log_dir: null              # null = the app's own log folder
  log_level: "info"          # "debug", "info", "warn", "error"
  log_keep_days: 30          # delete older log files; false = keep all of them

build:
  type: "r-shiny"            # Application language (autodetected if omitted)
  runtime_strategy: "shinylive"  # shinylive, auto-download, bundled, system, container
  platforms:                 # Target platform: the system you build on
    - mac
  architectures:             # Target architectures
    - arm64
  formats:                   # Extra installers: deb, rpm (Linux), msi (Windows); a build skips the other systems'
    - deb

window:
  width: 1200                # Window width (pixels) the first time the app opens
  height: 800                # Window height (pixels) the first time the app opens

server:
  port: 3838                 # Port for the app's R or Python server

icon: "branding/icon.png"    # One square PNG, 1024 by 1024 or larger; Tauri makes every size

# Optional icons for one system. They replace the icon made from `icon`:
# icons:
#   mac: "branding/icon.icns"
#   win: "branding/icon.ico"
#   linux: "branding/icon.png"

rust:
  version: null              # null = any Rust 1.94.0 or newer; "stable" or "1.100.1" = exactly that

dependencies:               # Runtime version pins and system packages
  auto_detect: true         # Scan the app for the packages it uses
  extra_packages: []        # Packages to add to those found
  r:
    version: null           # null or "latest" = newest portable R; "4.6.1" = exact
    bioconductor: null      # null = the release that goes with R; "3.24" = that release; false = off
    packages: []            # R packages to install alongside the app
    repos:                  # CRAN-compatible repositories
      - "https://cloud.r-project.org"
    lib_path: null          # Library path for installed packages; null = R's default
    prune: true             # Bundled only: remove package tests, R manuals and news
    local_packages: []      # Bundled only: package source folders or .tar.gz files
  python:
    version: null           # null = maintained pin; "latest" = live query; "3.12.0" = exact
    packages: []            # Python packages to install alongside the app
    index_urls:             # Package indexes; the first is the main one
      - "https://pypi.org/simple"
  tauri:
    version: null           # null = maintained pin; "latest" = live query from crates.io; "2.13.0" = exact
  # system_packages: extra apt packages installed in the container image
  # system_packages:
  #   - libgdal-dev
  #   - libpq-dev

container:                   # Used when runtime_strategy is "container"
  engine: "docker"           # "docker" or "podman"
  image: null                # Container image (null = build one from the built-in Dockerfile)
  tag: null                  # null = resolved runtime version; "latest" for your own image
  pull_on_start: true        # Pull the image at every start (only with image set)
  volumes:                   # Host-to-container volume map (not a list)
    "~/shared-data": "/data"
  env:                       # Environment variable map (not a list)
    SHINY_LOG_LEVEL: "debug"

splash:                      # Startup screen
  enabled: true
  duration: 1500             # Shortest time to show it (ms)
  background: null           # null = the _brand.yml color
  image: null                # PNG logo, up to 128 px square
  text: "Loading..."
  text_color: "#333333"

preloader:                   # Progress screen
  style: "spinner"           # "spinner", "bar" or "dots"
  message: "Loading application..."
  background: null           # null = the _brand.yml color

tray:
  enabled: false
  minimize_to_tray: true
  close_to_tray: false
  tooltip: null              # null = the app name
  icon: null                 # PNG file; null = the app icon, if it is a PNG

menu:
  enabled: true
  template: "default"        # "default" or "minimal"
  show_dev_tools: false      # Build the app with DevTools
  help_url: null             # http://, https:// or mailto: address for Help > Documentation

lifecycle:
  show_phase_details: true
  error_show_logs: true
  startup_timeout: 180000    # ms
  shutdown_timeout: 10000    # ms
  custom_splash_html: null
  custom_error_html: null
  prompt_before_install: false
  prompt_runtime_version: false

signing:                     # Passwords never go in this file
  sign: false
  mac:
    identity: null
    team_id: null
    notarize: false
  win:
    sign_command: null
    certificate_thumbprint: null
    certificate_file: null
    timestamp_url: "http://timestamp.digicert.com"
  linux:
    gpg_sign: false

updates:                     # See the Auto Updates article
  enabled: false
  provider: "github"         # "github" or "generic" ("s3" is not supported yet)
  check_on_startup: true
  auto_download: false
  auto_install: false
  pubkey: null               # The public key's text, or the path of its .pub file
  github:
    owner: null
    repo: null
    private: false
  generic:
    url: null

installer:
  app_id: null               # null = "com.shinytauri.<slug>"
  license_file: null         # Windows installer license page
  per_machine: null          # Windows: true = install for all users
  webview2: "download"       # Windows: "download", "embed", "offline" or "skip"

# Multi-app suite (2+ apps behind one launcher)
# apps:
#   - id: "dashboard"
#     name: "Dashboard"
#     path: "./apps/dashboard"
#     type: "r-shiny"                   # Optional per-app override (default: build.type)
#     runtime_strategy: "shinylive"     # Optional per-app override (default: build.runtime_strategy)
#     description: "Main dashboard"
#     icon: "icons/dash.png"
#   - id: "admin"
#     name: "Admin Panel"
#     path: "./apps/admin"
```

> **Order of precedence**
>
> When
> [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
> runs, it merges three sources in priority order:
>
> 1.  **Function arguments** passed directly to
>     [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
> 2.  **Config file** values from `_shinytauri.yml`
> 3.  **Built-in defaults**
>
> A function argument always wins. So
> `export(appdir = "app", destdir = "out", app_name = "Override")` uses
> `"Override"` even if the config file says something else, and
> everything else falls through to the config or the defaults.

## File paths

Paths in `_shinytauri.yml` are relative to the directory that holds the
file: the app directory, or the suite root of a [multi-app
suite](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/multi-app-suites.md).
The R working directory does not matter, so
`export("path/to/app", "output")` finds the same files from anywhere.
`~` expands to your home directory, and absolute paths are used as they
are. These keys name files:

- `icon` and the entries of `icons`
- `splash.image`
- `tray.icon`
- `signing.win.certificate_file`
- `installer.license_file`
- `updates.pubkey`, when it is a path
- the entries of `dependencies.r.local_packages`
- `path` and `icon` in each `apps` entry

Path arguments follow the usual R rule instead:
`export(icon = "icon.png")` looks for `icon.png` in the working
directory.
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
also uses the paths in its `config` argument as given, relative to the
working directory.

When one of these files does not exist, the message names the key and
the full path that was checked. A missing app icon stops
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
just as a missing `icon` argument does, and so does a missing
`installer.license_file` or `dependencies.r.local_packages` entry. A
missing splash image, tray icon, or launcher icon gives a warning, and
the build uses the default instead. A missing
`signing.win.certificate_file` gives a warning when
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
signs a Windows build.

Paths that the app uses later on the end user’s machine, such as
`log_dir`, `dependencies.r.lib_path`, and the host side of
`container.volumes`, are not resolved: they are used there as written.

## Section reference

### `app`

Application metadata.

| Key | Type | Default | Description |
|----|----|----|----|
| `name` | string | Directory name | Display name: the title of the startup screen, the About dialog, and the names of the macOS app and of the installers (see below for the characters that change). In a single app it never sets the slug |
| `slug` | string | Directory name | The app’s identity: lowercase letters, digits, and hyphens, starting and ending with a letter or digit (see below) |
| `version` | string | `"1.0.0"` | Version number for the built application: one to three numbers without leading zeros, such as `"1.2"` (read as `1.2.0`), optionally followed by a prerelease such as `-beta.1`. Write it in quotes: YAML reads `1.0` as the number 1 |
| `description` | string | `null` | Shown in Help \> About and written to the installer metadata. With `null`, About shows no description and the metadata holds `"<slug> - Shiny Tauri App"` |
| `author` | string or map | `null` | `"Name <email> (url)"`, where the email and URL are optional, or a map with `name`, `email`, and `url`. Its name is the installers’ publisher. Help \> About shows the name and, with an email, an Email button |
| `homepage` | string | `null` | An `http://` or `https://` URL. Adds a Visit Website button to Help \> About |
| `copyright` | string | `null` | Shown in Help \> About, the macOS About panel, and the installer metadata; `null` leaves the notice out |

Line breaks in `description`, `author`, and `copyright` become spaces,
because the installer metadata holds a single line.

Tauri names the macOS app, the installers, and the Windows install
folder after the app name, so the name has to work as a file name.
Straight double quotes and apostrophes become typographic ones, the
characters `/ \ : * ? < > |` are removed, and runs of spaces become one.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
warns and shows the result. A name with nothing left becomes the slug.
The name and the slug may each take at most 219 bytes with version
`1.0.0`, and less with a longer version, because the installers’ file
names hold at most 255 bytes. A letter outside ASCII takes two to four
bytes.

The tools that build the Windows installers start a variable with `$`,
so the app name, `app.description`, the author’s name, and
`app.copyright` cannot contain one.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
stops a build that includes Windows when one of them does, before it
converts anything, and warns when you build for another system, so that
you find out early.

YAML reads some names as something other than text: `Yes` becomes true,
and `2048` a number. Write such a name in quotes, as in `name: "Yes"`.

> **Settle the slug before you release**
>
> `name` is what people see; `slug` is what the system tracks. The slug
> names the app’s program file, its folders under `~/.shinytauri` (logs,
> window size, and the app copy of a container app), its container
> image, and its update files. Unless `installer.app_id` is set, it also
> gives the app ID, `com.shinytauri.<slug>`, which macOS and the Windows
> `.msi` use to recognize an installed copy and update it. A build with
> a different slug is a different app to them.
>
> `app.name` sets only the display name. The slug comes from `app.slug`.
> Without it, a single app takes its slug from the `app_name` argument
> of
> [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
> and, when you give none, from the name of its folder. So without
> `app.slug`, the app’s identity is the name of its folder, and renaming
> or moving the folder between releases makes installed copies treat the
> new build as another app. A suite takes its slug from `app_name`, else
> `app.name`, else its folder. An `app_name` with no ASCII letters or
> digits, such as one written only in Chinese characters, gives no slug,
> so the folder’s name is used.
> [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
> prints the slug next to the display name, and says when it came from
> the folder.
> [`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md)
> and
> [`wizard()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/wizard.md)
> write the folder’s slug into the file, so the identity survives a
> renamed or moved folder from then on.
>
> The `.exe` installer on Windows finds an installed copy by the app’s
> name, and cannot replace a copy that names another author. Keep
> `app.name` and the author’s name too.
>
> To give a new app a slug that matches its display name, set it before
> the first release:
>
> ``` yaml
> app:
>   name: "Sales Dashboard"
>   slug: "sales-dashboard"
> ```
>
> Once an app is released, keep its slug.

### `build`

The build process and its targets.

| Key | Type | Default | Description |
|----|----|----|----|
| `type` | string | autodetect | Application language (see below). Autodetected from files in `appdir` if omitted. |
| `runtime_strategy` | string | `"shinylive"` | How the app’s runtime reaches the user (see below) |
| `platforms` | list | Current platform | Target operating systems: `mac`, `win`, `linux`. Tauri builds only for the system it runs on (see below) |
| `architectures` | list | Current arch | Target CPU architectures: `x64`, `arm64` |
| `formats` | list | none | Installers to build besides the default ones: `deb` and `rpm` on Linux, `msi` on Windows |

The default installers are an `.app` and a `.dmg` on macOS, an `.exe`
installer on Windows, and an AppImage on Linux. `formats` adds to them.
Each system builds the formats it knows and skips the others, so one
`_shinytauri.yml` can serve a build on each system. An unknown format
warns. An `msi` always installs for all users.

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
builds each listed architecture in turn. Without `architectures`, the
build is for the architecture of the machine that runs it. With more
than one, the installers go into `dist/<Rust target>`, such as
`dist/x86_64-apple-darwin`; building for an architecture other than the
machine’s needs its Rust target, which `install_rust(arch = )` adds. The
`platform` and `arch` arguments of
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
override these lists, each only its own: with `architectures: [arm64]`
in the file, `export(arch = "x64")` builds for x64.

**Valid `type` values:** `r-shiny` (an `app.R` or `ui.R`/`server.R`
Shiny app) or `py-shiny` (an `app.py` Shiny for Python app).

**Valid `runtime_strategy` values:**

| Strategy | Description |
|----|----|
| `shinylive` | Compiles to WebAssembly and runs inside the window via WebR or Pyodide (default) |
| `auto-download` | Downloads R or Python on first launch, caches for reuse |
| `bundled` | Embeds a portable R or Python runtime inside the app at build time |
| `system` | Uses R or Python already installed on the end user’s machine |
| `container` | Runs the app inside a Docker or Podman container |

All five strategies work with both `r-shiny` and `py-shiny`, except that
R apps cannot use `bundled` or `auto-download` on Linux, since portable
R has no Linux build. See the [Runtime
Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md)
vignette for the full discussion.

From macOS 27 on, `shinylive` apps run R on the page’s own thread. The
window does not react while R computes, and
[`readline()`](https://rdrr.io/r/base/readline.html),
[`browser()`](https://rdrr.io/r/base/browser.html) and
`webr::eval_js(await = TRUE)` fail. A UTF-16 text file that R downloads
arrives there as UTF-8.

> **Cross-platform caveats**
>
> Tauri cannot build for another system. A Mac builds macOS apps, a
> Windows machine Windows apps, and a Linux machine Linux apps.
> [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
> stops before it converts anything when `platforms` or the `platform`
> argument names another system; `build = FALSE` prepares the app
> without building it. To release for several systems, build on each, as
> the [GitHub
> Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
> article shows. A `bundled` or `auto-download` build embeds a runtime
> for one platform and one architecture, so it stops when
> `architectures` lists more than one. See the Runtime Strategies
> vignette for the full story.

### `icon` and `icons`

A single top-level `icon` entry is the simplest and recommended shape.
Point it at a square PNG of 1024×1024 pixels or larger, and Tauri makes
every size and format the system needs (`.icns` for macOS, `.ico` for
Windows, and the PNGs). A smaller PNG still builds, with a warning, and
its large sizes look blurred. A PNG that is not square is padded with
transparency to a square. An `.icns` file serves macOS only and an
`.ico` file Windows only: the other systems keep the default icon, and
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
warns about it before anything is built. A file of any other format is
not used, and
[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
reports it too.

``` yaml
icon: "branding/icon.png"
```

If you want different artwork on one system (for example, a monochrome
Windows icon alongside a full-color macOS icon), add that system’s file
to the `icons` map. It replaces the icon made from `icon` on that
system:

| Key | Type | Format | Description |
|----|----|----|----|
| `mac` | string | `.icns` | macOS icon, used for a macOS build |
| `win` | string | `.ico` | Windows icon, used for a Windows build |
| `linux` | string | `.png` | Linux icon; it is the app icon only when `icon` is not set and Linux is the first target |

Paths are relative to the app directory, or to the suite root of a
multi-app suite, whatever the working directory (see [File
paths](#file-paths)). The app icon is `icon` when it is set, and
otherwise the `icons` entry for the first target platform. The `icon`
argument of
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
overrides both, and is relative to the working directory. When `icon` is
set, `icons.mac` replaces the macOS icon only if it is an `.icns` file,
and `icons.win` the Windows icon only if it is an `.ico` file. If the
chosen file does not exist,
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
stops with an error that names the key and the path it checked. When no
icon is set at all, the build uses a default icon. On Windows, the
installer and its uninstaller show the app icon too.

> **Creating icons**
>
> Start from one 1024×1024 PNG. That single file is enough for the
> default `icon:` path; Tauri handles the conversions. If you need
> hand-tuned `.icns` or `.ico` artwork, convert with
> [iconutil](https://developer.apple.com/library/archive/documentation/GraphicsAnimation/Conceptual/HighResolutionOSX/Optimizing/Optimizing.html)
> on macOS, [ImageMagick](https://imagemagick.org/), or any online
> converter.

### `window`

The size of the app’s window.

| Key      | Type    | Default | Description                           |
|----------|---------|---------|---------------------------------------|
| `width`  | integer | `1200`  | Window width in pixels (minimum 100)  |
| `height` | integer | `800`   | Window height in pixels (minimum 100) |

These set the size the first time the app opens. After that, the app
opens at the size and place its window last had.

### `server`

The port of the app’s server.

| Key | Type | Default | Description |
|----|----|----|----|
| `port` | integer | `3838` | Port for the app’s R or Python server (1 to 65535). When it is taken, the app uses a free one. A `shinylive` app ignores it. A container app uses it inside the container, and the engine maps it to a port of its own |

### `rust`

The Rust toolchain that compiles the app.

| Key | Type | Default | Description |
|----|----|----|----|
| `version` | string | `null` | `null`: any Rust 1.94.0 or newer. `"stable"` or a version such as `"1.100.1"` or `"1.94"`: that toolchain. A Rust that is not managed by rustup must match a version number exactly. Anything else is dropped with a warning |

[`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
installs Rust 1.100.1, and `install_rust(version = )` another one. See
[Getting
Started](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/getting-started.md).

### `dependencies`

Controls runtime version pins and (for the container strategy)
system-level apt packages.

#### Version keys

Each runtime has a `version` key under its own sub-section. Three values
are accepted:

| Value | Effect |
|----|----|
| `null` or omitted | R: the newest portable R build for the target platform, looked up at build time. Python and Tauri: the maintained pin included with shinytauri |
| `"latest"` | Queries the upstream source at build time for the newest available version. For R this is the same as `null` |
| A version string such as `"4.6.1"` | Uses that exact version for the build |

When the newest R cannot be looked up, for example on a machine with no
network, the build uses the R version built into shinytauri and says so.
Set `r.version` to build with the same R every time.

The maintained pins for Python and Tauri are updated with each
shinytauri release. Using `null` is recommended for most projects: you
get a version known to work, and you can pin explicitly when you need a
specific release.

A custom R or Python version must correspond to a build the upstream
source actually publishes. The maintained pin resolves offline; other
versions are resolved against the upstream releases at build time
(portable-r for R, python-build-standalone for Python), so a very old
patch version may no longer be available. If a pin cannot be resolved,
the build aborts with a message pointing you back to the maintained
default.

| Key | Type | Default | Description |
|----|----|----|----|
| `r.version` | string | `null` | R version for `bundled`, `auto-download`, and `container` strategies. `null` uses the newest portable R, with the built-in version as the offline fallback; set a version for the same R on every build |
| `python.version` | string | `null` | Python version for `bundled`, `auto-download`, and `container` strategies |
| `tauri.version` | string | `null` | Tauri version the app is built with: a full `major.minor.patch` version of Tauri 2, `2.13.0` or later. `"latest"` asks crates.io for the newest |

The Tauri CLI that builds the app is pinned by shinytauri and is not set
in `_shinytauri.yml`. A Tauri version with a newer minor version than
the CLI’s warns, since the CLI may not know what it added. A version
outside Tauri 2 or below 2.13.0 stops the build.

`r.version` and `python.version` apply only to the `bundled`,
`auto-download`, and `container` strategies. They have no effect under
`shinylive`, where the R or Python runtime is the WebR or Pyodide
version provided by the `shinylive` package (set upstream, not
configurable here), or under `system`, where the app runs against the
end user’s installed R or Python.

#### Detection and extra packages

| Key | Type | Default | Description |
|----|----|----|----|
| `auto_detect` | boolean | `true` | Automatically scan the app source to detect required R or Python packages (applies to `bundled`, `auto-download`, and `container` strategies) |
| `extra_packages` | list of strings | `[]` | Additional packages to include beyond those auto-detected |

#### R-specific dependency options

These keys sit under `dependencies.r` and apply to the `bundled`,
`auto-download`, and `system` strategies, except `r.prune` and
`r.local_packages`, which only the `bundled` strategy uses.
`r.packages`, `r.repos`, and `r.bioconductor` apply to the `container`
strategy too.

| Key | Type | Default | Description |
|----|----|----|----|
| `r.packages` | list of strings | `[]` | R packages to install alongside the app |
| `r.repos` | list of strings | `["https://cloud.r-project.org"]` | CRAN-compatible repository URLs to use when installing R packages |
| `r.bioconductor` | string or `false` | `null` | Bioconductor release for packages that are not on `r.repos`. Unset or `null`: the release that goes with the app’s R. A release in quotes, such as `"3.24"`: that release. `false`: no Bioconductor lookup. See [Bioconductor packages](#bioconductor-packages) |
| `r.lib_path` | string | `null` | Custom library path where R packages are installed; `null` uses the default R library |
| `r.prune` | boolean | `true` | Remove package test suites and R’s own tests, manuals, and news from the embedded runtime (see below) |
| `r.local_packages` | list of strings | `[]` | Package source folders or `.tar.gz` source tarballs to install into a bundled R library; see [Local R packages](#local-r-packages) |

#### Pruning the bundled R runtime

With the `bundled` strategy, shinytauri trims the embedded R runtime
after installing your packages, leaving out files that a running app
does not use:

- the test suites (`tests/`, `testme/`, `tinytest/`) of every installed
  package, including R’s base and recommended packages;
- R’s own regression tests;
- R’s PDF and HTML manuals and its news and FAQ files.

Everything else stays. Package code, data, help pages, `examples/`,
`demo/`, NEWS files, and `include/` headers are kept, because some
packages and apps read them at runtime: `shinyjs::runExample()` reads
its examples, a “What’s new” panel may show a package’s `NEWS.md`, and
[`Rcpp::sourceCpp()`](https://rdrr.io/pkg/Rcpp/man/sourceCpp.html) needs
the headers. R’s license files (`COPYING`, and `COPYRIGHTS` with the
notices that binary distributions of R must include), its author list,
and the mirror lists that
[`utils::getCRANmirrors()`](https://rdrr.io/r/utils/chooseCRANmirror.html)
reads are kept too.

Pruning is on by default. To bundle the runtime exactly as installed,
turn it off:

``` yaml
dependencies:
  r:
    prune: false
```

Write `true` or `false` without quotes. A quoted `"true"` or `"false"`
is read as the matching value with a warning; any other value stops the
build before anything is downloaded.

#### Local R packages

`r.local_packages` installs R packages that are not on a repository,
such as your own in-house packages, into the R library of a `bundled`
build. List package source folders (the folder that holds `DESCRIPTION`)
or source tarballs as `R CMD build` creates them:

``` yaml
build:
  runtime_strategy: "bundled"

dependencies:
  r:
    local_packages:
      - ../mypkg                         # a source folder next to the app
      - ../vendor/otherpkg_1.2.0.tar.gz  # a source tarball
```

- Only R apps that use the `bundled` strategy can use local packages.
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  stops with an error when the key is set for any other strategy, or for
  a suite without a bundled R app.
- Relative paths resolve against the folder that holds
  `_shinytauri.yml`: the app directory, or the suite root for a
  multi-app suite. A suite reads `local_packages` only from its root
  `_shinytauri.yml`, not from the config files of its apps.
- [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  checks every entry before it downloads anything. Zip files and binary
  builds (such as the `.tgz` files CRAN publishes for macOS) are
  rejected, because local packages are compiled for the bundled R.
- A source folder is first built into a tarball in a temporary directory
  with the bundled R’s `R CMD build`, so nothing is compiled or written
  inside it. The build runs after the package’s dependencies are
  installed, so help pages whose `\Sexpr` macros need the package at
  build time work too.
- The `Depends`, `Imports`, and `LinkingTo` packages of each local
  package are installed first, from `r.repos` or from Bioconductor (see
  [Bioconductor packages](#bioconductor-packages)). `Remotes:` fields
  are not read, so list a dependency that is not on a repository under
  `local_packages` too, or add its repository to `r.repos`.
- Local packages install in dependency order among themselves, so the
  order of the list does not matter. Local packages that depend on each
  other in a cycle stop the build.
- A local package replaces a repository package with the same name.
- Each package must load in a fresh R session from the bundled library,
  or the build stops with the load error and the last lines of the
  install output. Building or installing one package may take up to 30
  minutes.
- Packages with C, C++, or Fortran code need a compiler toolchain that
  works with the bundled R on the build machine, such as the Xcode
  Command Line Tools on macOS or Rtools on Windows.
- Compiled code is linked on the build machine. System libraries that a
  package links against, such as Homebrew libraries found by its
  `configure` script or named in `~/.R/Makevars`, are not copied into
  the app, so they must also be installed on your users’ machines.
- Keep package sources outside the app directory: everything in the app
  directory is copied into the app.

#### Bioconductor packages

For every strategy except `shinylive`,
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
checks that each R package the app uses is on `r.repos` before anything
is downloaded, and so is each package those packages need through their
`Depends`, `Imports`, and `LinkingTo` fields.
[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
runs the same check.

A package that is not on `r.repos` is looked for on the Bioconductor
release that goes with the app’s R, such as Bioconductor 3.24 for R 4.6.
That covers the Bioconductor packages the app uses, such as Biostrings,
the ones a CRAN package needs, such as impute and preprocessCore for
WGCNA, and the ones the local packages of a `bundled` build need. When
the release has any of them,
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
adds the release’s software, annotation, and experiment-data
repositories after `r.repos` and says so:

    Biostrings is on Bioconductor 3.24, the release for R 4.6; adding its
    repositories.

There is nothing to configure: the sequence tool in
`inst/demos/demo-bioc`, which uses Biostrings, has no `_shinytauri.yml`.
An app whose packages are all on `r.repos` builds as before and reads
nothing from Bioconductor.

- **The release follows the app’s R.** Each Bioconductor release goes
  with one R version, such as R 4.6, so the release comes from
  `r.version`, or from the newest portable R when that is not set. When
  Bioconductor has only its development version for the app’s R, as in
  the weeks between a new version of R and Bioconductor’s matching
  release, the build uses it and warns. Set `r.version` to an earlier R
  to build against a finished release.
- **`system` apps choose on each user’s computer.** The build checks the
  packages against the current Bioconductor release, and the app picks
  the release for the user’s R when it first starts. It reads
  Bioconductor’s list of releases, or the copy saved in the app at build
  time when it cannot, and installs from that release. If the R library
  already has Bioconductor’s `BiocVersion` package (BiocManager installs
  it) from a release that goes with that R, the app keeps that release,
  so one library does not mix releases.
- **Addresses copied into `r.repos` are replaced.** Bioconductor
  addresses in `r.repos`, such as those `BiocManager::repositories()`
  prints, are taken out and replaced by the repositories of the release
  for the app’s R, with a note when that is a different release. In a
  `system` app, each user’s R decides instead. An address counts as
  Bioconductor’s when it starts with
  `https://bioconductor.org/packages/<release>/`.
- **`r.bioconductor` sets the release.** A release in quotes, such as
  `"3.24"`, makes the build use that release. When the app uses
  Bioconductor packages, the build stops if that release does not go
  with the app’s R. In a `system` app any release stops the build, since
  each user’s R decides. Write the release in quotes: YAML reads `3.20`
  without quotes as `3.2`, a different release. `false` turns the lookup
  off, and a Bioconductor address in `r.repos` is then used as it is.

``` yaml
dependencies:
  r:
    version: "4.6.2"
    bioconductor: "3.23"   # R 4.6 goes with Bioconductor 3.23 and 3.24
```

`shinylive` apps are not checked: `shinylive` gets Bioconductor packages
through shinylive itself, from the development branch builds on
`bioc.r-universe.dev`.

#### R packages that are not on the repositories

A package that is on neither `r.repos` nor the Bioconductor release,
such as one installed on your machine from GitHub or a local folder,
stops the export with an error that names it and says where your
installed copy came from.
[`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
fails on it too. The error suggests what to do for that source:

- **A repository address**, such as an r-universe: the `repos` lines for
  `_shinytauri.yml` with that address added, ready to paste.
- **GitHub, GitLab, or Bitbucket**: the owner’s r-universe address, if
  they have one, or else the package’s source under `local_packages` in
  a `bundled` build. Most GitHub packages are on
  [r-universe](https://r-universe.dev).
- **Bioconductor**, when the release the export searched does not have
  the package, because it was removed from Bioconductor or your copy
  came from another release: update your copy, or set `r.version` to an
  R whose release has the package.
- **A local folder, or not installed**: a repository that has the
  package, such as an r-universe, or the package’s source under
  `local_packages` in a `bundled` build.

If the app runs without the package, set `auto_detect: false` and list
the packages the app needs under `r.packages`, as the error also says. A
package that the app needs only through another package gives the same
advice in a warning, which names the package that needs it, and the
export goes on.

The check reads the source package index of each repository. A
repository that cannot be reached is passed over. If a package is then
not found on the others,
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
warns and goes on, so an offline build still works. It warns the same
way when Bioconductor’s list of releases cannot be read.

#### Python-specific dependency options

These keys sit under `dependencies.python` and apply to the `bundled`,
`auto-download`, and `system` strategies.

| Key | Type | Default | Description |
|----|----|----|----|
| `python.packages` | list of strings | `[]` | Python packages to install alongside the app |
| `python.index_urls` | list of strings | `["https://pypi.org/simple"]` | Package index URLs used when installing Python packages: the first is the main index and the others are extra ones |

#### Python requirements

shinytauri reads the app’s `requirements.txt`, or the `dependencies` of
the `[project]` table in `pyproject.toml` when there is no
`requirements.txt`. It keeps their versions and environment markers:
`pandas==2.2.3` installs that version, and
`numpy==2.4.6 ; python_full_version < '3.12'` installs only where its
marker matches. The app installs every package from a wheel, by name,
from the indexes in `python.index_urls`.

- A requirement that points at a URL, a git repository, or a path stops
  the export and fails
  [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md),
  since the app cannot install it from an index. This covers
  `name @ url` entries, `git+https://` and `-e` lines, wheel and archive
  paths, and `pyproject.toml` dependencies that `[tool.uv.sources]`
  takes from git, a URL, a path, or a workspace. Depend on a released
  version instead, or publish a wheel to an index and list that index in
  `python.index_urls`.

- pip options in `requirements.txt`, such as `--extra-index-url` or
  `-r other.txt`, are not read, and
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  warns about each one. List indexes in `python.index_urls`, and copy
  the packages of a file that `-r` names into this one.

- A dependency that `[tool.uv.sources]` takes from a named uv index
  gives a warning. Add that index’s URL to `python.index_urls`.

- `uv.lock` is not read. To pin every package a uv project resolves,
  write the lock to a `requirements.txt` in the app directory:

  ``` bash
  uv export --no-hashes --no-dev --no-emit-project -o requirements.txt
  ```

  Without `--no-emit-project`, the file lists the project itself as an
  editable install, which stops the export. Hashes in a
  `requirements.txt` are dropped, so pip does not check them.

- At launch, the `system` and `auto-download` strategies check the
  installed packages by name and install the missing ones, so a package
  that is already installed stays at its installed version.

#### `system_packages`

A list of apt package names installed in the container image at build
time. Used only when `runtime_strategy` is `"container"`.

For R apps, shinytauri already queries the Posit Package Manager
system-requirements service to auto-detect system libraries required by
your R packages (for example, `libgdal-dev` for `sf`) and installs them
automatically. `system_packages` is the escape hatch for anything not
covered by that auto-detection.

For Python apps, auto-detection is not performed. `system_packages` is
the only way to add system-level libraries to the image.

| Key | Type | Default | Description |
|----|----|----|----|
| `system_packages` | list of strings | `null` | Extra apt packages installed in the container image (container strategy only) |

**Example:**

``` yaml
dependencies:
  r:
    version: "4.6.1"        # the same R on every build; null = newest portable R
  python:
    version: null           # use maintained pin
  tauri:
    version: "latest"       # resolve the newest Tauri from crates.io at build time
  system_packages:
    - libgdal-dev
    - libpq-dev
```

`system_packages` has no effect for `shinylive`, `bundled`,
`auto-download`, or `system` strategies.

### `container`

Used when `runtime_strategy` is `"container"`. Ignored otherwise.

| Key | Type | Default | Description |
|----|----|----|----|
| `engine` | string | `"docker"` | Container engine: `"docker"` or `"podman"` |
| `image` | string | `null` | Container image name. `null`: the app builds an image of its own, `shinytauri/<slug>:<tag>`, from the built-in Dockerfile for `build.type`; see [Container Strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/container-strategy.md) |
| `tag` | string | `null` | Image tag. For the bundled Dockerfile (`image: null`), defaults to the resolved runtime version (e.g. `"4.6.1"` for R). For a BYO `image`, defaults to `"latest"`. |
| `pull_on_start` | boolean | `true` | With `image` set, pull the image at every start; when the pull fails, the app uses the copy already there. Without `pull_on_start`, the app pulls only when the image is missing. An app’s own image is never pulled |
| `volumes` | map | [`{}`](https://rdrr.io/r/base/Paren.html) | Host-to-container volume mounts (`host: container`); see below |
| `env` | map | [`{}`](https://rdrr.io/r/base/Paren.html) | Environment variables (`KEY: value`) |

**Example:**

``` yaml
container:
  engine: "docker"
  image: "rocker/shiny"
  tag: "4.4.1"
  pull_on_start: true
  volumes:
    "~/shared-data": "/data"
  env:
    SHINY_LOG_LEVEL: "DEBUG"
```

In `volumes`, the host side is a full path (`~` stands for the user’s
home folder) or the name of a volume, and the container side is a full
path that is not `/` or `/app`, with an optional `:ro` or `:rw`. The app
refuses to start when a host path climbs out of its folder with `..`,
holds a `:` or `,`, or is a disk’s root, the user’s home folder or a
folder above it, a system folder such as `/etc` or `/usr`, shinytauri’s
own folder, or the engine’s socket.

`env` values are written into the built app, so keep passwords and
tokens out of them; see [Secrets and per-user
credentials](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.html#secrets-and-per-user-credentials).

### `apps`

Defines a multi-app suite: two or more Shiny apps packaged in one
desktop app with a launcher screen. At least two entries are required.
Any entry can override `build.type` or `build.runtime_strategy`, which
is how mixed-strategy suites work. One constraint applies: within a
language, all native apps (`system`, `bundled`, `auto-download`) must
share one strategy; `shinylive` and `container` apps combine freely.
Export aborts on a conflict. See the [Multi-App
Suites](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/multi-app-suites.md)
vignette for details.

| Key | Type | Required | Description |
|----|----|----|----|
| `id` | string | yes | Unique identifier (URL-safe) |
| `name` | string | yes | Display name in the launcher |
| `path` | string | yes | Path to the app directory, relative to the suite root |
| `type` | string | no | App type override (default: `build.type`) |
| `runtime_strategy` | string | no | Runtime strategy override (default: `build.runtime_strategy`) |
| `description` | string | no | Short description shown in the launcher |
| `icon` | string | no | Image for the app’s launcher card, relative to the suite root |

**Example:**

``` yaml
apps:
  - id: "dashboard"
    name: "Dashboard"
    path: "./apps/dashboard"
    description: "Sales analytics dashboard"
  - id: "admin"
    name: "Admin Panel"
    path: "./apps/admin"
    type: "py-shiny"
    description: "User management"
```

See the [Multi-App
Suites](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/multi-app-suites.md)
vignette for mixed-strategy examples and launcher customization.

### `logging`

Controls where and how the app writes its log files.

| Key | Type | Default | Description |
|----|----|----|----|
| `log_dir` | string | `null` | Directory for log files; `null` writes to `~/.shinytauri/apps/<slug>/logs`, one file for each day. A path that starts with `~` is under the user’s home folder. Any other value must be a full path that the app’s user can write to: a relative path gets the default folder, with a warning in the log. If the directory cannot be created, no log file is written |
| `log_level` | string | `"info"` | Logging verbosity: `"debug"`, `"info"`, `"warn"`, or `"error"` |
| `log_keep_days` | integer or `false` | `null` | How many days of log files to keep. The app deletes older ones when it starts. `false` keeps all of them. `null` means 30 days in the app’s own log folder, and all of them in a `log_dir` that you set |

**Example:**

``` yaml
logging:
  log_level: "debug"        # log_dir is unset, so logs go to ~/.shinytauri/apps/<slug>/logs
  log_keep_days: 90         # delete log files that are older than 90 days
```

In a `log_dir` that other programs also write to, set `log_keep_days`
only if they have no files named like `app-2026-12-14.log`. The app
deletes by that name.

The same keys are also accepted under `app`, such as `app.log_dir`,
which is where earlier versions of
[`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md)
put them. If both places set a key to different values, the `logging`
value wins and shinytauri warns.

### `lifecycle`

Controls the lifecycle window that fills the gap between launch and app
readiness. See the
[Customizations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/customizations.md)
guide for the visual options (splash image, preloader style, etc.). The
keys below govern behavior and timeout rather than appearance.

| Key | Type | Default | Description |
|----|----|----|----|
| `show_phase_details` | boolean | `true` | Show the phase-detail line under the preloader headline |
| `error_show_logs` | boolean | `true` | Show the collapsible error-log block in the error state |
| `startup_timeout` | integer (ms) | `180000` | Maximum milliseconds to wait for the R, Python, or container server to answer before showing a startup error |
| `shutdown_timeout` | integer (ms) | `10000` | Maximum milliseconds to wait for backend teardown before force-quitting or installing an update |
| `custom_splash_html` | string | `null` | Raw HTML replacing the entire splash state; `null` uses the built-in splash |
| `custom_error_html` | string | `null` | Raw HTML replacing the entire error state; `null` uses the built-in error view |
| `prompt_before_install` | boolean | `false` | Prompt the user before installing missing R or Python packages |
| `prompt_runtime_version` | boolean | `false` | Show a runtime-version picker when multiple R or Python installations are detected. An `auto-download` app with Bioconductor packages always uses the R it downloads, which matches the app’s Bioconductor release |

### `splash`, `preloader`, `menu`, and `tray`

These sections shape the screens and menus around your app. The
[Customizations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/customizations.md)
article explains each one, with pictures.

| Key | Type | Default | Description |
|----|----|----|----|
| `splash.enabled` | boolean | `true` | Show the startup screen; with `false`, the window opens on the progress screen |
| `splash.duration` | integer (ms) | `1500` | Shortest time to show the startup screen |
| `splash.background` | string | `null` | CSS color; `null` uses the `_brand.yml` color |
| `splash.image` | string | `null` | PNG logo, shown up to 128 px square |
| `splash.text` | string | `"Loading..."` | Text under the app name |
| `splash.text_color` | string | `"#333333"` | CSS color of that text |
| `preloader.style` | string | `"spinner"` | `"spinner"`, `"bar"`, or `"dots"` |
| `preloader.message` | string | `"Loading application..."` | Headline of the progress screen |
| `preloader.background` | string | `null` | CSS color; `null` uses the `_brand.yml` color |
| `menu.enabled` | boolean | `true` | Build the application menu |
| `menu.template` | string | `"default"` | `"default"` or `"minimal"` |
| `menu.show_dev_tools` | boolean | `false` | Build the app with DevTools and add Toggle Developer Tools to the View menu |
| `menu.help_url` | string | `null` | `http://`, `https://`, or `mailto:` address that Help \> Documentation opens |
| `tray.enabled` | boolean | `false` | Show a tray icon |
| `tray.minimize_to_tray` | boolean | `true` | The minimize button hides the window in the tray |
| `tray.close_to_tray` | boolean | `false` | The close button hides the window in the tray instead of quitting |
| `tray.tooltip` | string | `null` | Text shown at first when the pointer rests on the icon; `null` uses the app name |
| `tray.icon` | string | `null` | PNG file; `null` uses the app icon when that is a PNG |

### `updates`

Lets installed apps update themselves. It needs a key pair and the build
settings in [Auto
Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md).

| Key | Type | Default | Description |
|----|----|----|----|
| `enabled` | boolean | `false` | Turn automatic updates on |
| `provider` | string | `"github"` | `"github"` or `"generic"`. `"s3"` is accepted by the file but stops the build, since it is not supported yet |
| `check_on_startup` | boolean | `true` | Look for an update when the app starts |
| `auto_download` | boolean | `false` | Download an update without asking |
| `auto_install` | boolean | `false` | Install a downloaded update when the app quits |
| `pubkey` | string | `null` | The update public key’s text, or the path of its `.pub` file |
| `github.owner`, `github.repo` | string | `null` | The GitHub account and repository that hold the releases |
| `github.private` | boolean | `false` | A private repository stops the build, since the app cannot sign in to read it |
| `generic.url` | string | `null` | `https://` folder that holds `latest.json` and the update files |

The `updates.s3` keys (`bucket`, `region`, `path`) are accepted without
a warning, but nothing reads them yet.

### `signing`

Code signing for release builds. Passwords and other credentials never
go in this file; they come from environment variables. See [Code Signing
and
Distribution](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)
for the certificates, the variables, and the setup on each platform.

| Key | Type | Default | Description |
|----|----|----|----|
| `sign` | boolean | `false` | Sign the builds [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md) makes; `export(sign = TRUE)` signs even when this is `false` |
| `mac.identity` | string | `null` | Signing identity, e.g. `"Developer ID Application: Your Name (TEAMID)"`; `null` finds one |
| `mac.team_id` | string | `null` | Apple Team ID, needed to notarize with an Apple ID; a team ID already set in `APPLE_TEAM_ID` wins |
| `mac.notarize` | boolean | `false` | The app is notarized whenever the notary credentials are set in the environment; `true` warns when they are not |
| `win.sign_command` | string | `null` | A command of your own that signs a file; `%1` stands for the file. The first of `sign_command`, `certificate_thumbprint`, and `certificate_file` that is set signs the app |
| `win.certificate_thumbprint` | string | `null` | SHA-1 hash of a certificate in the Windows certificate store |
| `win.certificate_file` | string | `null` | Path to a `.pfx` or `.p12` certificate; `null` uses `WIN_CSC_LINK` or `CSC_LINK` |
| `win.timestamp_url` | string | `"http://timestamp.digicert.com"` | Timestamp server for Windows signatures |
| `linux.gpg_sign` | boolean | `false` | Sign the AppImage and the `rpm` with the keys in the environment; a `deb` cannot be signed |

Without signing, a macOS app gets an ad-hoc signature, which names
nobody but which macOS needs to run it.

### `installer`

Controls installer branding and behavior for the installers on Windows.

| Key | Type | Default | Description |
|----|----|----|----|
| `app_id` | string | `null` | Unique application identifier (e.g. `"com.example.myapp"`): letters, digits, hyphens and periods, and not `com.tauri.dev`; `null` uses `"com.shinytauri.<slug>"` |
| `license_file` | string | `null` | Path to a license file, relative to the app directory, that the Windows installer shows before installing. Plain text (UTF-8), `.rtf`, or `.html` |
| `per_machine` | boolean | `null` | `true` installs the Windows `.exe` for all users, which needs administrator rights on every install and update. `null` and `false` install for the current user. An `msi` always installs for all users |
| `webview2` | string | `"download"` | How the Windows installer gets WebView2, which draws the window: `"download"` has the installer download it, `"embed"` puts the small bootstrapper in the installer (about 1.8 MB), `"offline"` puts the full installer in (about 127 MB), and `"skip"` leaves it out. `"download"` and `"embed"` need an internet connection when the app is installed |
| `one_click`, `allow_to_change_installation_directory` | boolean | `null` | Settings from shinyelectron. Tauri’s Windows installers are always a wizard that asks where to install the app, so `one_click: true` and `allow_to_change_installation_directory: false` warn that they have no effect |

**Example:**

``` yaml
installer:
  app_id: "com.example.my-dashboard"
  license_file: "LICENSE.txt"
  webview2: "embed"
```

> **Decide on `per_machine` before the first release**
>
> A per-machine install goes to Program Files, and every later update
> shows an administrator prompt. Standard users cannot write to Program
> Files, and R Shiny runs an app with its own folder as the working
> directory, so an app that writes files next to `app.R` fails for them.
> Turning `per_machine` on for an app that was already released per-user
> moves the next install there too. A standard user who approves that
> prompt with an administrator’s credentials can end up with the old
> per-user copy still installed next to the new one.

> **Build Windows installers on Windows**
>
> Tauri builds only for the system it runs on, so a Windows installer is
> always built on Windows. The [GitHub
> Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
> workflow does this.

## Common recipes

Each recipe sets `slug` next to `name`. When you copy one into an app
that is already released, use the slug it was released under, which is
its directory name unless you set another.

### Development setup

Fast iteration while you work:

``` yaml
app:
  name: "My App (Dev)"
  slug: "my-app-dev"
  version: "0.0.1"

window:
  width: 1000
  height: 700
```

### Production build

For distribution. Run it on the system you release for, and build on
each system in turn:

``` yaml
app:
  name: "Production App"
  slug: "production-app"
  version: "1.0.0"

build:
  type: "r-shiny"
  runtime_strategy: "shinylive"
  architectures:
    - arm64
    - x64

window:
  width: 1200
  height: 800

icon: "branding/icon.png"
```

This recipe leaves out `platforms`, so each build is for the system it
runs on. On an Apple silicon Mac it builds for arm64 and then for x64,
which needs `install_rust(arch = "x64")` once. Tauri cannot build for
another system, so build on each operating system you release for, as
the [GitHub
Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
workflow does.

### Native R app with bundled runtime

Bundle R inside the app:

``` yaml
app:
  name: "Analytics Tool"
  slug: "analytics-tool"
  version: "1.0.0"

build:
  type: "r-shiny"
  runtime_strategy: "bundled"

dependencies:
  r:
    version: "4.4.1"
```

A bundled build embeds R for one platform and architecture, so this
recipe leaves out `platforms` and `architectures`, and each build
targets the machine it runs on. Build on each operating system you
release for, as the [GitHub
Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
workflow does.

### Multi-app suite

Several apps behind one launcher:

``` yaml
app:
  name: "My App Suite"
  slug: "my-app-suite"
  version: "1.0.0"

build:
  type: "r-shiny"
  runtime_strategy: "auto-download"

apps:
  - id: "dashboard"
    name: "Dashboard"
    path: "./apps/dashboard"
    description: "Sales analytics"
  - id: "admin"
    name: "Admin Panel"
    path: "./apps/admin"
    type: "py-shiny"
    description: "User management"
```

## Invalid values

shinytauri validates values on read and degrades gracefully rather than
aborting the build:

- Invalid `type` values warn and fall back to autodetect.
- Invalid `runtime_strategy` values warn and fall back to `shinylive`.
- Invalid platforms and architectures are dropped with a warning. When
  none is left, the build targets the current platform or architecture.
  A platform that is not the system you build on stops
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md).
- Invalid `build.formats` entries warn and are left out.
- An invalid `container.engine` warns and uses `docker`.
- An invalid `installer.webview2` warns and uses `"download"`.
- An invalid `rust.version`, such as the number `1.94` written without
  quotes or `"latest"`, warns and is dropped; the build then takes any
  Rust 1.94.0 or newer.
- Window dimensions under 100 pixels warn and use defaults.
- Invalid port numbers warn and use `3838`.
- A `lifecycle.startup_timeout` or `lifecycle.shutdown_timeout` that is
  not a whole number of milliseconds from 1000 to 2147483647 warns and
  uses the default.
- An `app.description` or `app.copyright` that is not text, or an
  `app.author` that is neither a string nor a map of `name`, `email`,
  and `url`, warns and is left out.

Keys that shinytauri does not recognize, such as a misspelled `widht` or
a key placed in the wrong section, are reported in a single warning that
lists each one by its dotted path (for example `window.widht`), and the
build goes on without them. Keys left over from shinyelectron, such as
`nodejs` and `dependencies.electron`, are reported this way too. Entries
under `apps` and the contents of maps such as `container.env` are not
checked.

The Windows installer flags are stricter. `per_machine` takes `true` or
`false`: a quoted `"true"` or `"false"` is read with a warning, and any
other value stops the build. A `license_file` that does not exist also
stops the build, before any runtime is downloaded. `installer.app_id`
must hold only letters, digits, hyphens and periods, and not be
`com.tauri.dev`, or the build stops.

`dependencies.r.prune` is stricter. A quoted `"true"` or `"false"` is
read as the matching value with a warning, but any other value stops the
build with an error before anything is downloaded, because falling back
to the default could remove files you meant to keep.

Every other setting that takes `true` or `false`, such as
`updates.enabled` or `tray.enabled`, stops the build with an error that
names the setting when it holds anything else. That includes a quoted
`"yes"` or `"false"`, which could otherwise turn on only part of a
feature, so write these values without quotes.

`app.homepage` is stricter: a value that is not an `http://` or
`https://` URL stops the build, because the About dialog opens it in the
browser. So is a `$` in the app name, `app.description`, the author’s
name, or `app.copyright` when the build includes Windows, because the
tools that build the Windows installers start a variable with `$`; for
other systems it only warns.

With `updates.enabled: true` and `updates.provider: generic`, a missing
`updates.generic.url`, or one that is not an `http://` or `https://`
address, stops the build. So does an address holding a backslash, a
space or a control character. An `http://` address warns unless the host
is `localhost` or `127.0.0.1`, because anyone on the network could
change what the app downloads. With updates on, `updates.provider: s3`
also stops the build, since S3 is not supported yet, and so does
`updates.github.private: true`, since the app cannot sign in to read a
private repository. See [Auto
Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md).

If the YAML itself fails to parse, shinytauri warns and uses all
defaults. This is deliberate: a broken config file should never block
you from producing a build during development.

## Next steps

- **[Getting
  Started](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/getting-started.md)**:
  first-time user walkthrough.
- **[Runtime
  Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md)**:
  deep dive on `build.runtime_strategy`.
- **[Customizations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/customizations.md)**:
  splash and progress screens, tray, and menus.
- **[Troubleshooting](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md)**:
  diagnosing build issues.
