# Build a Tauri application

Turns an app folder into a Tauri project in `output_dir` and builds its
installers with the Tauri CLI. The Rust toolchain, the Tauri CLI and
this system's build tools are checked before anything is written. Cargo
builds in a folder of the cache that every app with the same Tauri
version and target shares, so Tauri's own code compiles once rather than
once per app; `cache_clear("cargo-target")` removes it. The copy of the
app's resources that each build leaves there is deleted before and after
the build. A copy that cannot be deleted gives a warning of class
`shinytauri_resource_copy_left` and does not change the build's result.

## Usage

``` r
build_tauri_app(
  app_dir,
  output_dir,
  app_name = NULL,
  app_type = "r-shiny",
  runtime_strategy = "shinylive",
  sign = FALSE,
  platform = NULL,
  arch = NULL,
  icon = NULL,
  config = NULL,
  overwrite = FALSE,
  verbose = TRUE
)
```

## Arguments

- app_dir:

  Character string. Path to the converted Shiny/shinylive application.

- output_dir:

  Character string. Path where the built Tauri app will be saved.

- app_name:

  Character string. Name of the application. If NULL, uses the name of
  the app_dir directory.

- app_type:

  Character string. Language of the Shiny app: `"r-shiny"` (default) or
  `"py-shiny"`. Unlike
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
  this function does **not** autodetect the language from source files –
  the default `"r-shiny"` is used when `app_type` is not supplied.
  Supply `"py-shiny"` explicitly for Python Shiny applications. The
  legacy values `"r-shinylive"` / `"py-shinylive"` are accepted with a
  deprecation warning and translate to the canonical language plus
  `runtime_strategy = "shinylive"`.

- runtime_strategy:

  Character string. Runtime strategy: `"shinylive"`, `"bundled"`,
  `"system"`, `"auto-download"`, or `"container"`. Default
  `"shinylive"`.

- sign:

  Logical. Whether to enable code signing for the built application.
  Default is FALSE. See the section on code signing. The `signing.sign`
  key of `config` is not read here;
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  reads it.

- platform:

  Character vector. Target platforms: "win", "mac", "linux". If NULL,
  builds for current platform. The `build.platforms` key of `config` is
  not read here;
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  reads it.

- arch:

  Character vector. Target architectures: "x64", "arm64". If NULL, uses
  current architecture. The `build.architectures` key of `config` is not
  read here;
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  reads it.

- icon:

  Character string. Path to application icon file, absolute or relative
  to the working directory. A PNG (1024x1024 or larger) serves every
  platform; an `.icns` file serves macOS only and an `.ico` file Windows
  only. The `icon` key of `config` is not read here, and its `icons`
  entries do not choose the app icon. A build for macOS or Windows still
  uses `icons.mac` (an `.icns` file) or `icons.win` (an `.ico` file) for
  that system's icon; one that does not exist is left out with a
  warning.

- config:

  List. Configuration from \_shinytauri.yml file (optional). Used for
  template variables like window dimensions, port, and app version. File
  paths in it, such as `splash.image`, `tray.icon`,
  `signing.win.certificate_file` and `installer.license_file`, are used
  as given: absolute, or relative to the working directory, like the
  `icon` argument.
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  reads `_shinytauri.yml` itself and first resolves those paths against
  the app directory. A splash image or tray icon that does not exist is
  left out with a warning; a missing license file stops the build.

- overwrite:

  Logical. Whether to overwrite existing output directory. Default is
  FALSE.

- verbose:

  Logical. Whether to display detailed progress information. Default is
  TRUE.

## Value

The absolute path of `output_dir`, invisibly.

## What it builds

In this development version:

- R and Python Shiny apps under every strategy, `"container"` included:
  the app's own image is built from `resources/dockerfiles/Dockerfile`
  on the user's machine at first launch, unless `container.image` names
  one.

- An R app under `"bundled"` or `"auto-download"` cannot target Linux,
  since portable R has no Linux build: it stops with an error of class
  `shinytauri_r_runtime_unsupported`.

- A `"bundled"` app gets a copy of the cached portable R or
  python-build-standalone, with the app's packages, in
  `resources/runtime`. The build stops with an error of class
  `shinytauri_build_failed` whose cause has class
  `shinytauri_dead_runtime_link` when a link in the cached runtime
  points to a file that does not exist,
  `shinytauri_python_packages_failed` when pip cannot install a Python
  app's packages, and `shinytauri_resource_symlink` when a link under
  `resources/` points to a folder or to nothing.

- Only for the system it runs on, since Tauri cannot build for another:
  a target for another system stops with an error of class
  `shinytauri_cross_build`. Each architecture builds in turn.

- The app and a disk image (`.dmg`) on macOS, an NSIS installer (`.exe`)
  on Windows, and an AppImage on Linux. `build.formats` in `config` adds
  an `msi` on Windows, and a `deb` and an `rpm` on Linux; formats of
  another system are skipped. They are copied into `<output_dir>/dist`,
  or, for several architectures, into `<output_dir>/dist/<Rust target>`,
  such as `dist/x86_64-apple-darwin`.

- With `updates.enabled`, the files of an update too. See the section on
  updates.

## Updates

With `updates.enabled` in `config` (see
[`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md))
the app looks for updates, and the build also leaves in `dist`

- the update file: the app as
  `<slug>_<version>_darwin-<arch>.app.tar.gz` on macOS, and on Windows
  and Linux the installers themselves, which get such names too;

- its signature, in a `.sig` file beside it;

- `latest.json`, in which the installed apps find the new version. For a
  release for several systems, join those of each build with
  [`merge_latest_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/merge_latest_json.md).

Such a build needs the key pair from
[`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md):
the public key in `updates.pubkey`, and the private key and its password
in the environment variables `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. It stops before it writes anything
when a key is missing (class `shinytauri_update_pubkey_missing` or
`shinytauri_update_key_missing`), when the key cannot sign
(`shinytauri_update_key_refused`), and when the two are not a pair
(`shinytauri_update_key_mismatch`). The key is never written into the
project. Any build, also one without updates, stops with class
`shinytauri_update_key_in_app` when a file of the app holds a private
key.

## Code signing

With `sign = TRUE` the build uses the settings in `signing` and reads
certificates and passwords from environment variables, by Tauri's names
or by those of electron-builder. No password is written into the
project. What is missing stops the build before it writes anything, with
a class such as `shinytauri_signing_no_identity`.

- On macOS the certificate comes from `CSC_LINK` (a path or base64 text)
  and `CSC_KEY_PASSWORD`, or from the keychain. The bundled R or Python
  is signed as well. The app is notarized when the credentials for it
  are set: `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD` and
  `APPLE_TEAM_ID`, or `APPLE_API_KEY_ID`, `APPLE_API_KEY_PATH` and
  `APPLE_API_ISSUER`. A signed app runs under Apple's hardened runtime.
  It can use the camera and the microphone, but not control other apps.

- On Windows it comes from `signing.win`, or from `WIN_CSC_LINK` or
  `CSC_LINK`.

- On Linux, with `signing.linux.gpg_sign`, the AppImage is signed with
  the key that `GPG_KEY` names, and an rpm with the one in
  `TAURI_SIGNING_RPM_KEY`. A deb stays unsigned.

Without `sign` those variables are ignored. A macOS app then gets an
ad-hoc signature, which names nobody but which macOS needs to run it.

## Examples

``` r
if (FALSE) { # interactive()
# Compiles the desktop shell with Rust, which takes minutes the first time
build_tauri_app(
  app_dir = example_app("r"),
  output_dir = file.path(tempdir(), "my-app"),
  app_name = "My App",
  runtime_strategy = "system"
)
}
```
