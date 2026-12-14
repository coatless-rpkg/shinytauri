# Building with GitHub Actions

Tauri builds an app only for the system it runs on: a disk image on
macOS, an `.exe` installer on Windows, an AppImage on Linux. GitHub
Actions has computers of each kind. shinytauri comes with a workflow
that builds your app on all of them, and creates a GitHub release when
you push a version tag.

![One git push starts four builds at once: macos-latest makes a .dmg for
Macs with Apple silicon, macos-15-intel a .dmg for Intel Macs,
windows-latest an .exe, and ubuntu-22.04 an .AppImage. For a tag such as
v1.1.0 they come together as a GitHub
release.](../reference/figures/ci-build-matrix.svg)![One git push starts
four builds at once: macos-latest makes a .dmg for Macs with Apple
silicon, macos-15-intel a .dmg for Intel Macs, windows-latest an .exe,
and ubuntu-22.04 an .AppImage. For a tag such as v1.1.0 they come
together as a GitHub
release.](../reference/figures/ci-build-matrix-dark.svg)

One push builds the app on each system. A version tag also makes a
release.

## Why automate

| Without it | With the workflow |
|----|----|
| You need a Mac, a Windows PC and a Linux computer | GitHub has one of each |
| A build depends on what is on your computer | Every build starts from a fresh one |
| You join the update files and upload them by hand | The workflow does it for each version tag |
| A problem on one system shows up late | Every push builds on all of them |

## Before you start

Put your app into a folder of its own in a GitHub repository. `app` is
the name that the workflow expects:

    my-project/
    ├── .github/
    │   └── workflows/
    │       └── build-app.yml
    └── app/
        ├── app.R               (or app.py)
        ├── requirements.txt    (for a Python app with packages)
        └── _shinytauri.yml

`_shinytauri.yml` belongs inside the app’s folder: shinytauri does not
look for it anywhere else. Set the name, the slug and the version there:

``` yaml
app:
  name: "My Dashboard"
  slug: "my-dashboard"
  version: "1.0.0"
```

The slug is how the system tells your app from others. Without it, it is
the name of the folder, here `app`, and two apps made this way are taken
for one. Keep it the same once people have the app.

## Use the bundled workflow

Copy the file into your repository:

``` r

dir.create(".github/workflows", recursive = TRUE, showWarnings = FALSE)
file.copy(
  system.file("templates", "github-actions-build.yml", package = "shinytauri"),
  ".github/workflows/build-app.yml"
)
```

This is the whole of it:

``` yaml
# GitHub Actions workflow for building shinytauri apps
#
# Builds your Shiny app as a Tauri desktop app on macOS, Windows and Linux. For
# a version tag it also creates a GitHub Release with the installers, and with
# one latest.json when the app has automatic updates.
#
# Usage:
# 1. Copy this file to .github/workflows/build-app.yml in your repository.
# 2. Set APP_FOLDER below to the folder of your Shiny app.
# 3. Push to build. For a release, set app.version in _shinytauri.yml, such as
#    "1.1.0", and push the tag v1.1.0. The two must match, since installed apps
#    look for an update in the release with that tag.
#
# Add the secrets you need under Settings > Secrets and variables > Actions. One
# that is not set counts as missing:
# * updates.enabled: TAURI_SIGNING_PRIVATE_KEY, the text of the private key from
#   generate_update_keys(), and TAURI_SIGNING_PRIVATE_KEY_PASSWORD.
# * signing.sign: the certificates and passwords that ?build_tauri_app names,
#   such as CSC_LINK. Give macOS and Windows their own certificates.
# * Releases in another repository, such as a public one when the code is
#   private: RELEASE_TOKEN, a token that may write the contents of that
#   repository. Name the repository in RELEASE_REPOSITORY below and in
#   updates.github in _shinytauri.yml.
#
# A pull request from a fork gets no secrets, so with updates or signing on its
# build stops.
#
# https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.html

name: Build the app

on:
  push:
    branches: [main, master]
    tags: ['v*']
  pull_request:
    branches: [main, master]
  workflow_dispatch:

permissions:
  contents: read

env:
  APP_FOLDER: app                             # Folder that holds your Shiny app
  RELEASE_REPOSITORY: ${{ github.repository }}  # Or another one, as "owner/name"

jobs:
  build:
    name: Build (${{ matrix.name }})
    runs-on: ${{ matrix.os }}
    strategy:
      fail-fast: false
      # Each runner builds for its own system, whatever build.platforms and
      # build.architectures in _shinytauri.yml list.
      matrix:
        include:
          - { name: mac-arm64, os: macos-latest,   platform: mac,   arch: arm64 }
          - { name: mac-x64,   os: macos-15-intel, platform: mac,   arch: x64 }
          - { name: win-x64,   os: windows-latest, platform: win,   arch: x64 }
          # An app built on an older Linux runs on newer ones too.
          - { name: linux-x64, os: ubuntu-22.04,   platform: linux, arch: x64 }
    steps:
      - uses: actions/checkout@v7

      - name: Install the Linux libraries
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends libwebkit2gtk-4.1-dev \
            build-essential pkg-config file libayatana-appindicator3-dev \
            librsvg2-dev libdbus-1-dev patchelf

      - uses: r-lib/actions/setup-r@v2
        with:
          use-public-rspm: true

      # Add the packages of an R app. A Python app needs actions/setup-python
      # and `pip install shiny shinylive` as well.
      - uses: r-lib/actions/setup-r-dependencies@v2
        with:
          packages: |
            github::coatless-rpkg/shinytauri
            any::shiny
            any::shinylive

      # The version in rust.version, or else the one that shinytauri is tested
      # with.
      - name: Install Rust
        shell: Rscript {0}
        run: |
          config <- shinytauri::show_config(Sys.getenv("APP_FOLDER"))
          shinytauri::install_rust(config$rust$version)

      - name: Build the app
        shell: Rscript {0}
        run: |
          shinytauri::export(Sys.getenv("APP_FOLDER"), "build",
                             platform = "${{ matrix.platform }}", arch = "${{ matrix.arch }}")
        env:
          # Updates
          TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}
          TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}
          # Code signing for macOS, and notarization
          CSC_LINK: ${{ runner.os == 'macOS' && secrets.CSC_LINK || '' }}
          CSC_KEY_PASSWORD: ${{ runner.os == 'macOS' && secrets.CSC_KEY_PASSWORD || '' }}
          APPLE_ID: ${{ runner.os == 'macOS' && secrets.APPLE_ID || '' }}
          APPLE_APP_SPECIFIC_PASSWORD: ${{ runner.os == 'macOS' && secrets.APPLE_APP_SPECIFIC_PASSWORD || '' }}
          APPLE_TEAM_ID: ${{ runner.os == 'macOS' && secrets.APPLE_TEAM_ID || '' }}
          # Code signing for Windows
          WIN_CSC_LINK: ${{ runner.os == 'Windows' && secrets.WIN_CSC_LINK || '' }}
          WIN_CSC_KEY_PASSWORD: ${{ runner.os == 'Windows' && secrets.WIN_CSC_KEY_PASSWORD || '' }}

      # On macOS the disk image has the app in it already.
      - uses: actions/upload-artifact@v7
        with:
          name: app-${{ matrix.name }}
          path: |
            build/tauri-app/dist/*
            !build/tauri-app/dist/*.app
            !build/tauri-app/dist/*.app/**
          if-no-files-found: error

  release:
    name: Create the release
    needs: build
    if: startsWith(github.ref, 'refs/tags/v')
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - name: Download the builds
        uses: actions/download-artifact@v8
        with:
          path: artifacts

      - uses: r-lib/actions/setup-r@v2
        with:
          use-public-rspm: true

      - uses: r-lib/actions/setup-r-dependencies@v2
        with:
          packages: github::coatless-rpkg/shinytauri

      # Installed apps read one latest.json, and each build wrote its own.
      - name: Join the update feeds
        shell: Rscript {0}
        run: |
          feeds <- list.files("artifacts", "^latest[.]json$", recursive = TRUE, full.names = TRUE)
          if (length(feeds) > 0) {
            shinytauri::merge_latest_json(feeds, "latest.json")
            feed <- jsonlite::read_json("latest.json")
            if (Sys.getenv("GITHUB_REF_NAME") != paste0("v", feed$version)) {
              stop("app.version is ", feed$version, ", so the tag must be v", feed$version)
            }
            # The apps look in the repository that updates.github names.
            repository <- Sys.getenv("RELEASE_REPOSITORY")
            urls <- vapply(feed$platforms, function(entry) entry$url, "")
            urls <- grep("^https://github[.]com/", urls, value = TRUE)
            named <- unique(sub("^https://github[.]com/([^/]+/[^/]+)/.*", "\\1", urls))
            if (any(tolower(named) != tolower(repository))) {
              stop("The apps look for updates in ", named, ", but this release goes to ", repository,
                   ". To release there, set RELEASE_REPOSITORY in this workflow to ", named,
                   " and add the secret RELEASE_TOKEN. Otherwise correct updates.github in _shinytauri.yml.")
            }
            file.remove(feeds)
          }

      - name: Create the GitHub Release
        uses: softprops/action-gh-release@v3
        with:
          repository: ${{ env.RELEASE_REPOSITORY }}
          token: ${{ secrets.RELEASE_TOKEN || github.token }}
          files: |
            artifacts/**/*
            latest.json
          generate_release_notes: true
          prerelease: ${{ contains(github.ref, '-alpha') || contains(github.ref, '-beta') }}
```

### Add your app’s packages

**An R app.** The workflow installs shiny and shinylive. With the
`shinylive` strategy, every other package that your app uses must be on
the build computer too. Add them to the `packages:` list of the build
job:

``` yaml
          packages: |
            github::coatless-rpkg/shinytauri
            any::shiny
            any::shinylive
            any::bslib
            any::DT
```

`app_dependencies("app")` lists them.

**A Python app.** With the `shinylive` strategy, add these two steps
before “Build the app”:

``` yaml
      - uses: actions/setup-python@v7
        with:
          python-version: "3.14"

      - run: pip install shiny shinylive
```

The packages in `requirements.txt` need no step. A `shinylive` export
puts those that Pyodide has into the app, and the app downloads the
others each time it starts. A `bundled` build installs them into the
app. With the other strategies they are installed on the user’s
computer.

### What the matrix builds

| Name        | Runner           | Builds                                        |
|-------------|------------------|-----------------------------------------------|
| `mac-arm64` | `macos-latest`   | A disk image for Macs with Apple silicon      |
| `mac-x64`   | `macos-15-intel` | A disk image for Macs with an Intel processor |
| `win-x64`   | `windows-latest` | An `.exe` installer                           |
| `linux-x64` | `ubuntu-22.04`   | An AppImage                                   |

Each build stays with its run on GitHub as an artifact, such as
`app-win-x64`. An app built on an older Linux also runs on newer ones,
which is why the Linux runner is not the latest.

### Push and tag

A push to `main` or `master`, or a pull request, builds the app:

``` bash
git add .github/workflows/build-app.yml app
git commit -m "Build the app on GitHub"
git push
```

For a release, set `app.version` in `_shinytauri.yml`, commit and push
it, and then push a tag that is `v` and that version:

``` bash
git tag v1.0.0
git push origin v1.0.0
```

The release job waits for all four builds. A tag with `-alpha` or
`-beta` in it becomes a prerelease.

### Status badge

``` markdown
[![Build the app](https://github.com/OWNER/REPO/actions/workflows/build-app.yml/badge.svg)](https://github.com/OWNER/REPO/actions/workflows/build-app.yml)
```

## Or add one step to your own workflow

If you already have a workflow, the action
[`shiny-to-tauri`](https://github.com/coatless-actions/shiny-to-tauri)
builds the app in one step. It installs R, Rust and what the app needs,
for R and Python apps, and uploads the installers as an artifact:

``` yaml
jobs:
  build:
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-22.04, macos-latest, windows-latest]
    steps:
      - uses: actions/checkout@v7
      - uses: coatless-actions/shiny-to-tauri@v1
        with:
          appdir: app
```

Its README shows how to make a release from the artifacts. When
installed apps should [update
themselves](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md),
use the bundled workflow, which also joins the update files.

## Customizing

### App in a different folder

Change `APP_FOLDER` at the top of the workflow:

``` yaml
env:
  APP_FOLDER: src/dashboard
```

### Fewer systems

Remove lines from the matrix. `build.platforms` and
`build.architectures` in `_shinytauri.yml` have no effect here, since
the workflow tells each runner what to build.

An R app with the `bundled` or `auto-download` strategy cannot be built
on Linux, so remove `linux-x64` for it.

### Strategy, icon and other settings

Set them in `_shinytauri.yml`.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
reads that file on every runner:

``` yaml
app:
  name: "My Dashboard"
  slug: "my-dashboard"
  version: "1.1.0"
build:
  runtime_strategy: "bundled"
```

See [Runtime
Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md)
and the [Configuration
Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md).

### The same shinytauri every time

The workflow installs the newest shinytauri from GitHub. To stay with
one, add a commit or a tag to its name, in both jobs:

``` yaml
            github::coatless-rpkg/shinytauri@<commit>
```

## Signing in CI

Add the secrets under **Settings \> Secrets and variables \> Actions**
in your repository, and set `signing.sign: true` in `_shinytauri.yml`.
The workflow passes these on to the build:

| Secret | What it holds |
|----|----|
| `CSC_LINK`, `CSC_KEY_PASSWORD` | The macOS certificate, a `.p12` file as base64 text, and its password |
| `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`, `APPLE_TEAM_ID` | The account for notarization |
| `WIN_CSC_LINK`, `WIN_CSC_KEY_PASSWORD` | The Windows certificate, a `.pfx` file as base64 text, and its password |

For any other way to sign, such as an API key from Apple or a signing
service for Windows, add its variables to the `env:` of the step “Build
the app”. [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)
has the list.

With `signing.sign: true` and no certificate, the build stops. If you
sign for one system only, leave `signing.sign` out of the file and pass
`sign` in the workflow:

``` r

shinytauri::export(Sys.getenv("APP_FOLDER"), "build",
                   platform = "${{ matrix.platform }}", arch = "${{ matrix.arch }}",
                   sign = "${{ matrix.platform }}" == "mac")
```

GitHub gives no secrets to a pull request from a fork, so its build
stops when signing or updates are on.

## Updates in CI

With [automatic
updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)
on, add the private key’s text as the secret
`TAURI_SIGNING_PRIVATE_KEY`, and its password as
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

The release job joins the four `latest.json` files into one. It stops
when the tag does not fit `app.version`, or when the release would go to
another repository than the one in `updates.github`.

**Private code.** Installed apps can read only a public repository. Keep
the code in the private one and release in a public one:

1.  Name the public repository in `RELEASE_REPOSITORY` in the workflow,
    and in `updates.github` in `_shinytauri.yml`.
2.  Create a token that may write the contents of that repository, and
    add it as the secret `RELEASE_TOKEN`.

## CI-specific troubleshooting

[Troubleshooting](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md)
has the problems that come up on any computer. These belong to GitHub
Actions.

### `Application directory does not exist: 'app'`

Your app is in another folder. Set `APP_FOLDER`.

### `Cannot convert to shinylive: required packages are not installed.`

The message names R packages that your app uses and that the runner
lacks. [Add them to the workflow](#add-packages).

### A package does not install on Linux

Some R packages need system libraries. `setup-r-dependencies` installs
those that it knows. Add any other to the step “Install the Linux
libraries”.

### The release job stops

- `app.version is 1.0.0, so the tag must be v1.0.0`: the tag and the
  version differ. Often `app.version` was forgotten. Correct it, commit
  and push, then move the tag to that commit:

  ``` bash
  git tag -d v1.1.0
  git push origin :refs/tags/v1.1.0
  git tag v1.1.0
  git push origin v1.1.0
  ```

- `The apps look for updates in <a>, but this release goes to <b>`:
  `updates.github` and `RELEASE_REPOSITORY` name different repositories.

- GitHub refuses to create the release in another repository:
  `RELEASE_TOKEN` is missing, or may not write there.

### Installed apps do not see a new release

A prerelease or a draft is not the latest release, which is where the
apps look.

## Next steps

- **[Code
  Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)**:
  the certificates, and how to get them.
- **[Automatic
  Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)**:
  what installed apps do with a release.
- **[Configuration
  Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md)**:
  every setting in `_shinytauri.yml`.
- **[Troubleshooting](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md)**:
  problems on any computer.
