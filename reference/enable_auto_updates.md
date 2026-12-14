# Enable Auto-Updates

Turns on automatic updates in `_shinytauri.yml`. The installed app then
looks for a newer version on GitHub Releases or on a web server of your
own, asks the user, and installs it.

## Usage

``` r
enable_auto_updates(
  appdir,
  provider = "github",
  owner = NULL,
  repo = NULL,
  url = NULL,
  check_on_startup = TRUE,
  auto_download = FALSE,
  auto_install = FALSE,
  verbose = TRUE,
  pubkey = NULL
)
```

## Arguments

- appdir:

  Character path to app directory containing `_shinytauri.yml`

- provider:

  Character update provider: `"github"` (the default) or `"generic"`.
  `"s3"` is not supported yet and will be added in a future release.

- owner:

  Character GitHub username or organization (required for github
  provider)

- repo:

  Character GitHub repository name (required for github provider)

- url:

  Character address of the folder that holds the update files (required
  for the generic provider). It must start with `http://` or `https://`
  and hold no backslash, space, `?` or `#`. `http://` warns unless the
  host is `localhost` or `127.0.0.1`.

- check_on_startup:

  Logical whether to check for updates when app starts. Default `TRUE`.

- auto_download:

  Logical whether to download updates automatically. Default `FALSE`.

- auto_install:

  Logical whether to install updates automatically on quit. Default
  `FALSE`.

- verbose:

  Logical whether to show progress messages. Default `TRUE`.

- pubkey:

  Character or `NULL`. The public key that checks the updates: its text,
  which
  [`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md)
  returns, or the path of its `.pub` file. The text is written to
  `updates.pubkey`. `NULL`, the default, keeps the key that is there.

## Value

Invisibly returns the path to the updated config file.

## Details

Updates need

1.  a key pair from
    [`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md),
    since the app installs only updates signed with its own private key;

2.  a place that everyone can read without signing in, such as the
    releases of a public GitHub repository.

### What the user sees

- With `check_on_startup` the app checks a few seconds after it opens.
  The Help menu has "Check for Updates..." as well.

- A new version is offered with a question. With `auto_download` it
  downloads without one.

- Once it is downloaded, the app asks to restart. With `auto_install` an
  update the user put off is installed when the app quits.

- Some updates ask for an administrator, whether the app restarts or
  quits:

  - on Windows, for an app installed from an `msi`, and for one built
    with `installer.per_machine`. The `msi` shows its progress as well;

  - on macOS, for an app in a folder that the user may not change;

  - on Linux, for an app installed from a `deb` or an `rpm`, but not for
    an AppImage.

- An update replaces the installed app where it is. A Linux AppImage
  keeps its file name, also when that has the old version in it. On
  macOS the app must be moved out of its disk image first.

Try it before the first release with the `update_version` argument of
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md).

### Update Providers

**GitHub Releases** (recommended for open source):

- Needs `owner` and `repo`. The app reads the latest release, so it
  never offers a draft or a prerelease.

- The repository must be public. For a private one the app would need a
  token, which everyone who has the app could take out. The releases can
  be in another, public repository than the code. Set
  `RELEASE_REPOSITORY` to it in the GitHub Actions template below.

**Generic HTTP Server**:

- For any static web server hosting the update files

- Needs `url`, the folder that holds the files, saved as
  `updates.generic.url` in `_shinytauri.yml`

- Use `https://`; an `http://` address warns unless the host is
  `localhost` or `127.0.0.1`

### Publishing an Update

1.  Raise `app.version` in `_shinytauri.yml`, such as to `"1.1.0"`.

2.  Set `TAURI_SIGNING_PRIVATE_KEY` and
    `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (see
    [`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md))
    and run
    [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
    on each system you publish for.
    [`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
    says which files end up in `destdir/tauri-app/dist/`.

3.  Join the `latest.json` files of the builds with
    [`merge_latest_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/merge_latest_json.md).

4.  On GitHub, create a release with the tag `v1.1.0`: `v` and the
    version. Upload the update files, their `.sig` files, the disk image
    and the joined `latest.json`. For the generic provider, upload them
    to the folder, with `latest.json` last.

The template `github-actions-build.yml`, which
`system.file("templates", "github-actions-build.yml", package = "shinytauri")`
finds, does this for each tag.

### Code Signing

The signature of an update is not a code signature. Without a
certificate, macOS and Windows warn the users who install the app for
the first time. Set `signing: sign: true` in your config for that
([`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
says where the certificates come from). Sign every version with the same
certificate.

## See also

[`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md)
for the key pair,
[`merge_latest_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/merge_latest_json.md)
for a release for several systems, and
[`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md)
for creating initial configuration

## Examples

``` r
# Enable GitHub-based updates on a temporary app
app <- file.path(tempdir(), "enable-updates-demo")
dir.create(app, showWarnings = FALSE)
writeLines("library(shiny)", file.path(app, "app.R"))
enable_auto_updates(app, owner = "myusername", repo = "myapp")
#> ℹ No config file found, creating one...
#> ✔ Auto-updates enabled with "github" provider
#> ℹ Updates will be published to: <https://github.com/myusername/myapp/releases>
#> ℹ Settings:
#> • Check on startup: TRUE
#> • Auto-download: FALSE
#> • Auto-install on quit: FALSE
#> ! No public key is set, so a build stops. Make a key pair with `generate_update_keys()` and set updates.pubkey.

# Enable with automatic download
enable_auto_updates(app, owner = "myorg", repo = "dashboard",
                    auto_download = TRUE)
#> ✔ Auto-updates enabled with "github" provider
#> ℹ Updates will be published to: <https://github.com/myorg/dashboard/releases>
#> ℹ Settings:
#> • Check on startup: TRUE
#> • Auto-download: TRUE
#> • Auto-install on quit: FALSE
#> ! No public key is set, so a build stops. Make a key pair with `generate_update_keys()` and set updates.pubkey.
```
