# The app's Tauri configuration

Builds the contents of `src-tauri/tauri.conf.json`. Every key exists in
the configuration schema of Tauri 2.13.0, the lowest version shinytauri
builds with. The window is not declared here: the wrapper opens it
itself, and never sets `withGlobalTauri`.

## Usage

``` r
tauri_conf(
  product_name,
  app_slug,
  version,
  identifier,
  config,
  bundles,
  signing = NULL
)
```

## Arguments

- product_name:

  Character. The product name from
  [`tauri_product_name()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_product_name.md).

- app_slug:

  Character. The app slug, which names the binary.

- version:

  Character. The version from
  [`tauri_app_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_app_version.md).

- identifier:

  Character. The identifier from
  [`tauri_identifier()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_identifier.md).

- config:

  List. The effective configuration.

- bundles:

  Character vector. The bundles to build, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

- signing:

  List. The `conf` of
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md),
  with what a signed build adds under `macOS` and `windows`, or `NULL`.

## Value

A list for
[`write_tauri_conf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_tauri_conf.md).
Values that are JSON arrays are wrapped in
[`I()`](https://rdrr.io/r/base/AsIs.html), so an array of one item stays
an array.

## Details

The bundle takes its text from
[`app_metadata()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_metadata.md):
the description (or `"<slug> - Shiny Tauri App"`), the copyright, the
author's name as the publisher and an http or https homepage.
`installer.license_file` becomes `licenseFile`, the copy that
[`copy_installer_license()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_installer_license.md)
writes, found from `src-tauri/`, when `bundles` holds a Windows
installer: on macOS Tauri would make the disk image ask for an
agreement. `installer.webview2` picks how the Windows installer gets
WebView2 (see
[WEBVIEW2_INSTALL_MODES](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/WEBVIEW2_INSTALL_MODES.md));
every mode but `skip` installs it silently.

`installer.per_machine` sets the NSIS installer's `installMode`, which
is Tauri's default, `currentUser`, when it is unset. An msi gets an
`upgradeCode` made from `identifier`. Tauri would make it from the
product name, so that an app with a new name would install beside the
old one.

A macOS app without a signature does not start on a Mac with Apple
silicon, so an unsigned build gets the ad-hoc identity `-`. Only a
signed build gets the hardened runtime, which Apple's notary service
wants. It keeps an app from what `entitlements.plist` does not allow:
that has the camera and the microphone, but not, for example, the
control of other apps. Tauri adds the `Info.plist` beside it, which has
the texts that macOS shows when it asks the user about the camera and
the microphone.

With updates on, Tauri also makes and signs the update files
(`createUpdaterArtifacts`), and the app reads the updater's settings
from `plugins.updater`
([`updater_conf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/updater_conf.md)).

With `menu.show_dev_tools` set to true, `build.features` selects the
wrapper crate's `devtools` feature, so the app is built with DevTools,
and with `tray.enabled` set to true its `tray` feature.
