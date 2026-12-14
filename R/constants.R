# Schema version of the manifests that the wrapper reads (dependencies.json,
# runtime-manifest.json, apps-manifest.json). Bump it when the shape of any
# of them changes in a backwards-incompatible way, together with the copies
# in the wrapper's manifest.rs and apps_manifest.rs. The wrapper warns on
# another version.
MANIFEST_SCHEMA_VERSION <- "2"

# Oldest Rust shinytauri builds with. rfd 0.18.0 and tauri 2.13.0 declare
# 1.92, the newest that any of the wrapper's crates asks for. The only place
# the minimum is written in code (DESCRIPTION repeats it, and a test keeps the
# two equal); bump it with runtime_versions$tauri and with the crate pins.
RUST_MIN_VERSION <- "1.94.0"

# shinytauri builds Tauri 2 apps only.
TAURI_MAJOR <- 2L

#' Lowest Tauri version shinytauri builds with
#'
#' A `dependencies.tauri.version` below it stops the build with class
#' `shinytauri_tauri_too_old` (see [resolve_tauri_build_version()]). The
#' wrapper is written and tested for this Tauri release, the pinned minor
#' version: Tauri 2.12 cannot be built with the pinned tauri-build and uses
#' webkit2gtk 2 rather than 3. Bump it with `runtime_versions$tauri` when
#' the wrapper moves to a new minor version.
#'
#' @format A version string, `"2.13.0"`.
#' @keywords internal
TAURI_MIN_VERSION <- "2.13.0"

#' How the Windows installer gets WebView2
#'
#' Maps each `installer.webview2` value to the `webviewInstallMode` type
#' Tauri writes into the Windows installer.
#'
#' @format A named character vector, setting value to Tauri type:
#' \describe{
#'   \item{download}{`"downloadBootstrapper"`: the installer downloads the
#'     WebView2 bootstrapper and runs it, which needs an internet connection
#'     (the default)}
#'   \item{embed}{`"embedBootstrapper"`: the installer holds the WebView2
#'     bootstrapper (about 1.8 MB), which still needs an internet connection}
#'   \item{offline}{`"offlineInstaller"`: the installer holds the full
#'     WebView2 installer (about 127 MB) and needs no internet connection}
#'   \item{skip}{`"skip"`: the installer does not install WebView2}
#' }
#' @keywords internal
WEBVIEW2_INSTALL_MODES <- c(
  download = "downloadBootstrapper",
  embed = "embedBootstrapper",
  offline = "offlineInstaller",
  skip = "skip"
)

#' Installer formats built only when asked for
#'
#' The formats `build.formats` takes, with the system that builds each one.
#' [build_bundles()] adds them to the bundles of [default_bundles()].
#'
#' @format A named character vector, Tauri's bundle name to platform:
#' \describe{
#'   \item{deb}{`"linux"`: a package for Debian and Ubuntu}
#'   \item{rpm}{`"linux"`: a package for Fedora, RHEL and openSUSE}
#'   \item{msi}{`"win"`: a Windows Installer package, which always installs
#'     for all users}
#' }
#' @keywords internal
EXTRA_FORMATS <- c(deb = "linux", rpm = "linux", msi = "win")

# Warn when the app's Tauri is this many minor versions or more behind the
# newest on crates.io
TAURI_SUPPORTED_MINORS <- 3L

# Toolchain names that rust.version and install_rust() accept
RUST_VERSION_PATTERN <- "^(stable|[0-9]+\\.[0-9]+(\\.[0-9]+)?)$"

#' Default configuration values for shinytauri
#'
#' A list containing all default values used when no configuration file
#' exists or when specific values are not provided.
#'
#' @format A named list with the following elements:
#' \describe{
#'   \item{window_width}{Default window width in pixels (1200)}
#'   \item{window_height}{Default window height in pixels (800)}
#'   \item{server_port}{Default local server port (3838)}
#'   \item{app_version}{Default application version ("1.0.0")}
#'   \item{valid_app_types}{Valid application types}
#'   \item{valid_platforms}{Valid target platforms}
#'   \item{valid_architectures}{Valid CPU architectures}
#'   \item{valid_runtime_strategies}{Valid runtime strategies}
#'   \item{valid_container_engines}{Valid container engines}
#'   \item{splash}{Default splash screen settings}
#'   \item{tray}{Default system tray settings}
#'   \item{menu}{Default application menu settings}
#'   \item{updates}{Default auto-update settings}
#'   \item{preloader}{Default preloader settings}
#'   \item{container}{Default container strategy settings}
#'   \item{dependencies}{Default dependency detection and runtime settings}
#'   \item{logging}{Default logging settings}
#'   \item{signing}{Default code-signing settings}
#'   \item{lifecycle}{Default lifecycle and prompt settings}
#'   \item{installer}{Default installer branding settings; \code{webview2}
#'     (\code{"download"}) is how the Windows installer gets WebView2, one of
#'     the names of [WEBVIEW2_INSTALL_MODES]}
#'   \item{runtime_versions}{Maintained "latest known" runtime version pins:
#'     \code{r}, \code{python} (\code{version} and \code{release}),
#'     \code{tauri}, and \code{rust} (the toolchain [install_rust()] installs)}
#'   \item{tauri_toolchain}{Pinned toolchain installers, not settable from
#'     config: \code{cli} (Tauri CLI version), \code{build} (tauri-build
#'     crate version, required exactly when the app uses the pinned Tauri),
#'     \code{rustup} (rustup-init version), and \code{cli_sha256} (named
#'     character vector, host triple to the SHA-256 of that host's prebuilt
#'     Tauri CLI archive)}
#'   \item{dependencies$tauri}{Default Tauri dependency settings; \code{version} is NULL (use pin) or a version string}
#'   \item{dependencies$system_packages}{Default system package list (NULL)}
#' }
#' @keywords internal
SHINYTAURI_DEFAULTS <- list(
  # Window dimensions
  window_width = 1200L,

  window_height = 800L,

  # Server settings
  server_port = 3838L,

  # App metadata
  app_version = "1.0.0",

  # Valid options for validation
  valid_app_types = c(
    "r-shiny",
    "py-shiny"
  ),

  valid_platforms = c(
    "win",
    "mac",
    "linux"
  ),

  valid_architectures = c(
    "x64",
    "arm64"
  ),

  # Runtime strategy options
  valid_runtime_strategies = c(
    "shinylive",
    "bundled",
    "system",
    "auto-download",
    "container"
  ),

  # Container engine options
  valid_container_engines = c(
    "docker",
    "podman"
  ),

  # Splash screen defaults
  splash = list(
    enabled = TRUE,
    duration = 1500L,    # minimum display time in ms before transitioning out
    background = NULL,   # null falls back to the _brand.yml background
    image = NULL,
    text = "Loading...",
    text_color = "#333333"
  ),

  # System tray defaults
  tray = list(
    enabled = FALSE,
    minimize_to_tray = TRUE,
    close_to_tray = FALSE,
    tooltip = NULL,  # Uses app_name if NULL
    icon = NULL      # Uses app icon if NULL
  ),

  # Application menu defaults
  menu = list(
    enabled = TRUE,
    template = "default",  # "default" or "minimal"
    show_dev_tools = FALSE,
    help_url = NULL
  ),

  # Auto-update defaults
  updates = list(
    enabled = FALSE,
    provider = "github",  # "github", "s3", "generic"
    check_on_startup = TRUE,
    auto_download = FALSE,
    auto_install = FALSE,
    pubkey = NULL,  # text of the public key, or the path of its .pub file
    github = list(
      owner = NULL,
      repo = NULL,
      private = FALSE
    ),
    s3 = list(
      bucket = NULL,
      region = "us-east-1",
      path = "/"
    ),
    generic = list(
      url = NULL
    )
  ),

  # Preloader defaults
  preloader = list(
    style = "spinner",  # "spinner", "bar", "dots"
    message = "Loading application...",
    background = NULL   # null falls back to the _brand.yml background
  ),

  # Container defaults
  container = list(
    engine = "docker",
    image = NULL,
    tag = NULL,
    pull_on_start = TRUE,
    volumes = list(),
    env = list()
  ),

  # Dependency defaults
  dependencies = list(
    auto_detect = TRUE,
    extra_packages = list(),
    r = list(
      version = NULL,   # NULL = latest R; pin to embed a specific version
      bioconductor = NULL,   # NULL = automatic; "3.24" = pin a release; FALSE = off
      packages = list(),
      repos = list("https://cloud.r-project.org"),
      lib_path = NULL,
      prune = TRUE,     # bundled only: remove package tests, R manuals and news
      local_packages = list()
    ),
    python = list(
      version = NULL,   # NULL = default Python; pin to embed a specific version
      packages = list(),
      index_urls = list("https://pypi.org/simple")
    ),
    tauri = list(version = NULL),
    system_packages = NULL
  ),

  # Maintained "latest known" runtime pins. SINGLE SOURCE OF TRUTH.
  # python and tauri are the defaults when dependencies.<runtime>.version is
  # unset. r is not: an unset R version is the newest portable R, looked up at
  # export time, and r is only the fallback when that lookup fails (offline).
  # rust is the toolchain install_rust() installs and the one preferred when
  # rust.version is unset, which accepts any Rust >= RUST_MIN_VERSION.
  # To bump: set r and tauri to the values returned by
  # r_portable_latest_version() and tauri_latest_version(), which looks up
  # crates.io, and rust to the newest stable from
  # channel-rust-stable.toml. For python, take the newest patch of the minor
  # line the default is on, and its release, from pbs_latest_release();
  # python_resolve_pbs("latest") answers the newest line instead, which can
  # be a newer minor. Then rebuild.
  runtime_versions = list(
    r        = "4.6.2",
    python   = list(version = "3.14.10", release = "20261124"),
    tauri    = "2.13.0",
    rust     = "1.100.1"
  ),

  # Tauri toolchain pins: not config-settable; bump here.
  tauri_toolchain = list(
    # A newer CLI may read an RTF license differently: see
    # installer_license_path().
    cli    = "2.13.0",
    # tauri-build for the pinned tauri (runtime_versions$tauri); a later
    # dependencies.tauri.version takes any tauri-build 2
    build  = "2.8.0",
    rustup = "1.29.3",
    # SHA-256 of each prebuilt CLI archive of the tauri-cli-v<cli> GitHub
    # release, by host triple
    cli_sha256 = c(
      "aarch64-apple-darwin"      = "222e3bf173cb79d80075dcabdc8df6c4def0776bdcd9229893cb410c64b635f4",
      "x86_64-apple-darwin"       = "afc5a3ac0bf7f598048ac185bbd86a287eb38b565ab39794de2cd121a4f6626c",
      "x86_64-pc-windows-msvc"    = "bc23ef46bd4fa12d8492a7b47c671b3da91aaff1599d127a39782d6fbd87d154",
      "aarch64-pc-windows-msvc"   = "ef6f7ff4f6ebb97a70168318f50211d1d01b28741290f2a5ffc86cb671ee0174",
      "x86_64-unknown-linux-gnu"  = "b1c20ce3911604d27a61b7c7db67bf621e316c6e9d75f52c4b77d78c7069d42a",
      "aarch64-unknown-linux-gnu" = "b10e939afea858b388d9383fdf2a3d045d024ade5bcae5045251b1c0b9a3562e"
    )
  ),

  # Logging defaults
  logging = list(
    log_dir = NULL,
    log_level = "info",
    log_keep_days = NULL
  ),

  # Code signing defaults
  signing = list(
    sign = FALSE,
    mac = list(
      identity = NULL,
      team_id = NULL,
      notarize = FALSE
    ),
    win = list(
      certificate_file = NULL,
      certificate_thumbprint = NULL,
      timestamp_url = "http://timestamp.digicert.com",
      sign_command = NULL
    ),
    linux = list(
      gpg_sign = FALSE
    )
  ),

  lifecycle = list(
    show_phase_details = TRUE,
    error_show_logs = TRUE,
    startup_timeout = 180000L,
    shutdown_timeout = 10000L,
    custom_splash_html = NULL,
    custom_error_html = NULL,
    prompt_before_install = FALSE,
    prompt_runtime_version = FALSE
  ),

  installer = list(
    app_id = NULL,
    license_file = NULL,
    one_click = NULL,   # read, but Tauri has no one-click installer
    allow_to_change_installation_directory = NULL,
    per_machine = NULL,
    webview2 = "download"
  )
)
