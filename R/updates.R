#' Enable Auto-Updates
#'
#' Turns on automatic updates in `_shinytauri.yml`. The installed app then looks
#' for a newer version on GitHub Releases or on a web server of your own, asks
#' the user, and installs it.
#'
#' @param appdir Character path to app directory containing `_shinytauri.yml`
#' @param provider Character update provider: `"github"` (the default) or
#'   `"generic"`. `"s3"` is not supported yet and will be added in a future
#'   release.
#' @param owner Character GitHub username or organization (required for github provider)
#' @param repo Character GitHub repository name (required for github provider)
#' @param url Character address of the folder that holds the update files
#'   (required for the generic provider). It must start with `http://` or
#'   `https://` and hold no backslash, space, `?` or `#`. `http://` warns
#'   unless the host is `localhost` or `127.0.0.1`.
#' @param check_on_startup Logical whether to check for updates when app starts. Default `TRUE`.
#' @param auto_download Logical whether to download updates automatically. Default `FALSE`.
#' @param auto_install Logical whether to install updates automatically on quit. Default `FALSE`.
#' @param verbose Logical whether to show progress messages. Default `TRUE`.
#' @param pubkey Character or `NULL`. The public key that checks the updates:
#'   its text, which [generate_update_keys()] returns, or the path of its
#'   `.pub` file. The text is written to `updates.pubkey`. `NULL`, the default,
#'   keeps the key that is there.
#'
#' @return Invisibly returns the path to the updated config file.
#'
#' @details
#' Updates need
#' 1. a key pair from [generate_update_keys()], since the app installs only
#'    updates signed with its own private key;
#' 2. a place that everyone can read without signing in, such as the releases of
#'    a public GitHub repository.
#'
#' ## What the user sees
#'
#' * With `check_on_startup` the app checks a few seconds after it opens. The
#'   Help menu has "Check for Updates..." as well.
#' * A new version is offered with a question. With `auto_download` it
#'   downloads without one.
#' * Once it is downloaded, the app asks to restart. With `auto_install` an
#'   update the user put off is installed when the app quits.
#' * Some updates ask for an administrator, whether the app restarts or quits:
#'     * on Windows, for an app installed from an `msi`, and for one built with
#'       `installer.per_machine`. The `msi` shows its progress as well;
#'     * on macOS, for an app in a folder that the user may not change;
#'     * on Linux, for an app installed from a `deb` or an `rpm`, but not for an
#'       AppImage.
#' * An update replaces the installed app where it is. A Linux AppImage keeps
#'   its file name, also when that has the old version in it. On macOS the app
#'   must be moved out of its disk image first.
#'
#' Try it before the first release with the `update_version` argument of
#' [run_tauri_app()].
#'
#' ## Update Providers
#'
#' **GitHub Releases** (recommended for open source):
#' * Needs `owner` and `repo`. The app reads the latest release, so it never
#'   offers a draft or a prerelease.
#' * The repository must be public. For a private one the app would need a
#'   token, which everyone who has the app could take out. The releases can be
#'   in another, public repository than the code. Set `RELEASE_REPOSITORY` to it
#'   in the GitHub Actions template below.
#'
#' **Generic HTTP Server**:
#' * For any static web server hosting the update files
#' * Needs `url`, the folder that holds the files, saved as
#'   `updates.generic.url` in `_shinytauri.yml`
#' * Use `https://`; an `http://` address warns unless the host is
#'   `localhost` or `127.0.0.1`
#'
#' ## Publishing an Update
#'
#' 1. Raise `app.version` in `_shinytauri.yml`, such as to `"1.1.0"`.
#' 2. Set `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`
#'    (see [generate_update_keys()]) and run [export()] on each system you
#'    publish for. [build_tauri_app()] says which files end up in
#'    `destdir/tauri-app/dist/`.
#' 3. Join the `latest.json` files of the builds with [merge_latest_json()].
#' 4. On GitHub, create a release with the tag `v1.1.0`: `v` and the version.
#'    Upload the update files, their `.sig` files, the disk image and the joined
#'    `latest.json`. For the generic provider, upload them to the folder, with
#'    `latest.json` last.
#'
#' The template `github-actions-build.yml`, which
#' `system.file("templates", "github-actions-build.yml", package = "shinytauri")`
#' finds, does this for each tag.
#'
#' ## Code Signing
#'
#' The signature of an update is not a code signature. Without a certificate,
#' macOS and Windows warn the users who install the app for the first time. Set
#' `signing: sign: true` in your config for that ([build_tauri_app()] says where
#' the certificates come from). Sign every version with the same certificate.
#'
#' @examples
#' # Enable GitHub-based updates on a temporary app
#' app <- file.path(tempdir(), "enable-updates-demo")
#' dir.create(app, showWarnings = FALSE)
#' writeLines("library(shiny)", file.path(app, "app.R"))
#' enable_auto_updates(app, owner = "myusername", repo = "myapp")
#'
#' # Enable with automatic download
#' enable_auto_updates(app, owner = "myorg", repo = "dashboard",
#'                     auto_download = TRUE)
#'
#' @seealso [generate_update_keys()] for the key pair, [merge_latest_json()]
#'   for a release for several systems, and [init_config()] for creating initial
#'   configuration
#' @export
enable_auto_updates <- function(appdir,
                                 provider = "github",
                                 owner = NULL,
                                 repo = NULL,
                                 url = NULL,
                                 check_on_startup = TRUE,
                                 auto_download = FALSE,
                                 auto_install = FALSE,
                                 verbose = TRUE,
                                 pubkey = NULL) {
  # Validate inputs
  validate_directory_exists(appdir, "Application directory")
  if (!is_nonempty_string(provider)) {
    cli::cli_abort(c(
      "{.arg provider} must be {.val github} or {.val generic}.",
      "x" = "It is not a single string."
    ))
  }
  supported_providers <- c("github", "generic")
  if (!provider %in% supported_providers) {
    cli::cli_abort(c(
      "Provider {.val {provider}} is not yet supported.",
      "i" = "The S3 provider is planned but not yet implemented.",
      "i" = 'Use {.code provider = "github"} or {.code provider = "generic"} instead.'
    ))
  }

  # Each provider takes only its own settings.
  if (provider == "github" && !is.null(url)) {
    cli::cli_abort(c(
      "{.arg url} is used only by the generic provider.",
      "i" = 'Use {.code provider = "generic"} to update from that address, or leave {.arg url} out for GitHub Releases.'
    ))
  }
  if (provider == "generic" && (!is.null(owner) || !is.null(repo))) {
    cli::cli_abort(c(
      "{.arg owner} and {.arg repo} belong to the GitHub provider.",
      "i" = 'Leave them out with {.code provider = "generic"}, which reads only {.arg url}.'
    ))
  }

  # Validate provider-specific requirements
  if (provider == "github") {
    if (is.null(owner) || is.null(repo)) {
      cli::cli_abort(c(
        "GitHub provider requires {.arg owner} and {.arg repo}",
        "i" = "Example: {.code enable_auto_updates(appdir, owner = 'myuser', repo = 'myapp')}"
      ))
    }
  }
  if (provider == "generic") {
    check_generic_update_url(url, arg = "url")
  }
  if (!is.null(pubkey)) {
    pubkey <- read_update_pubkey(pubkey, getwd(), arg = "pubkey")
  }

  # Read existing config
  config_path <- find_config(appdir)

  if (is.null(config_path)) {
    if (verbose) {
      if (fs::file_exists(fs::path(appdir, LEGACY_CONFIG_FILENAME))) {
        # A config file is there, but not one shinytauri reads.
        cli::cli_alert_info("Creating {.file {CONFIG_FILENAME}} from the defaults: shinytauri does not read {.file {LEGACY_CONFIG_FILENAME}}, so its settings are not carried over. To keep them, rename that file to {.file {CONFIG_FILENAME}} and call {.fn enable_auto_updates} again.")
      } else {
        cli::cli_alert_info("No config file found, creating one...")
      }
    }
    init_config(appdir, verbose = FALSE)
    config_path <- find_config(appdir)
  }

  # Read and update config
  config <- yaml::read_yaml(config_path)

  # Set updates configuration. A new public key would shut out the apps that
  # have the old one, so a key that is there stays.
  pubkey <- pubkey %||% config$updates$pubkey
  config$updates <- list(
    enabled = TRUE,
    provider = provider,
    check_on_startup = check_on_startup,
    auto_download = auto_download,
    auto_install = auto_install
  )
  config$updates$pubkey <- pubkey

  # Add provider-specific settings
  if (provider == "github") {
    config$updates$github <- list(
      owner = owner,
      repo = repo,
      private = FALSE
    )
  }
  if (provider == "generic") {
    config$updates$generic <- list(url = url)
  }

  # Write updated config
  yaml::write_yaml(config, config_path)

  if (verbose) {
    cli::cli_alert_success("Auto-updates enabled with {.val {provider}} provider")

    if (provider == "github") {
      cli::cli_alert_info("Updates will be published to: {.url https://github.com/{owner}/{repo}/releases}")
    }
    if (provider == "generic") {
      cli::cli_alert_info("Updates will be read from: {.url {url}}")
    }

    cli::cli_alert_info("Settings:")
    cli::cli_bullets(c(
      "*" = "Check on startup: {.val {check_on_startup}}",
      "*" = "Auto-download: {.val {auto_download}}",
      "*" = "Auto-install on quit: {.val {auto_install}}"
    ))
    if (is.null(pubkey)) alert_missing_update_key()
  }

  invisible(config_path)
}

#' Disable Auto-Updates
#'
#' Disables automatic update checking in the configuration file.
#'
#' @param appdir Character path to app directory
#' @param verbose Logical whether to show progress messages. Default `TRUE`.
#'
#' @return Invisibly returns the path to the updated config file.
#'
#' @examples
#' # Disable updates on a temporary app
#' app <- file.path(tempdir(), "disable-updates-demo")
#' dir.create(app, showWarnings = FALSE)
#' writeLines("library(shiny)", file.path(app, "app.R"))
#' enable_auto_updates(app, owner = "myusername", repo = "myapp", verbose = FALSE)
#' disable_auto_updates(app)
#'
#' @export
disable_auto_updates <- function(appdir, verbose = TRUE) {
  validate_directory_exists(appdir, "Application directory")

  config_path <- find_config(appdir)

  if (is.null(config_path)) {
    cli::cli_abort("No configuration file found in: {.path {appdir}}")
  }

  config <- yaml::read_yaml(config_path)

  if (is.null(config$updates) || !isTRUE(config$updates$enabled)) {
    if (verbose) {
      cli::cli_alert_info("Auto-updates are already disabled")
    }
    return(invisible(config_path))
  }

  config$updates$enabled <- FALSE
  yaml::write_yaml(config, config_path)

  if (verbose) {
    cli::cli_alert_success("Auto-updates disabled")
  }

  invisible(config_path)
}

#' Check Auto-Update Status
#'
#' Reports the current auto-update configuration status.
#'
#' @param appdir Character path to app directory
#'
#' @return Invisibly returns the `updates` configuration list, which is always
#'   present because `read_config()` deep-merges defaults. Elements include
#'   `enabled` (logical, `FALSE` by default when auto-updates have never been
#'   enabled), `provider` (character), `check_on_startup`, `auto_download`,
#'   `auto_install` (logical), `pubkey` (character, only when it is set),
#'   `github` (a list with `owner`, `repo`,
#'   `private`), used by the GitHub provider, and `generic` (a list with
#'   `url`), used by the generic HTTP provider.
#'
#' @examples
#' # Check update configuration on a temporary app
#' app <- file.path(tempdir(), "check-updates-demo")
#' dir.create(app, showWarnings = FALSE)
#' writeLines("library(shiny)", file.path(app, "app.R"))
#' enable_auto_updates(app, owner = "myusername", repo = "myapp", verbose = FALSE)
#' check_auto_update_status(app)
#'
#' @export
check_auto_update_status <- function(appdir) {
  validate_directory_exists(appdir, "Application directory")

  config <- read_config(appdir)

  cli::cli_h2("Auto-Update Status")

  if (!isTRUE(config$updates$enabled)) {
    cli::cli_alert_warning("Auto-updates are {.strong disabled}")
    cli::cli_alert_info("Enable with GitHub Releases: {.code shinytauri::enable_auto_updates(appdir, owner = '...', repo = '...')}")
    cli::cli_alert_info("Or with a generic HTTP server: {.code shinytauri::enable_auto_updates(appdir, provider = 'generic', url = '...')}")
    return(invisible(config$updates))
  }

  cli::cli_alert_success("Auto-updates are {.strong enabled}")

  provider <- config$updates$provider %||% "github"
  cli::cli_alert_info("Provider: {.val {provider}}")

  if (provider == "github") {
    owner <- config$updates$github$owner
    repo <- config$updates$github$repo

    if (!is.null(owner) && !is.null(repo)) {
      cli::cli_alert_info("Repository: {.url https://github.com/{owner}/{repo}}")
    }
  }
  if (provider == "generic") {
    url <- config$updates$generic$url
    cli::cli_alert_info("Address: {.url {url}}")
  }

  cli::cli_alert_info("Settings:")
  cli::cli_bullets(c(
    "*" = "Check on startup: {.val {config$updates$check_on_startup %||% TRUE}}",
    "*" = "Auto-download: {.val {config$updates$auto_download %||% FALSE}}",
    "*" = "Auto-install: {.val {config$updates$auto_install %||% FALSE}}"
  ))
  if (is.null(config$updates$pubkey)) alert_missing_update_key()

  invisible(config$updates)
}

# Say what a build needs besides the settings.
alert_missing_update_key <- function() {
  cli::cli_alert_warning("No public key is set, so a build stops. Make a key pair with {.fn generate_update_keys} and set {.field updates.pubkey}.")
}

#' Check the address of a generic update server
#'
#' The generic provider reads `latest.json` and the update files from a folder
#' on a static web server. The address must be an `http://` or `https://` URL.
#' Plain `http://` lets anyone on the network change what the app downloads, so
#' it warns unless the host is `localhost` or `127.0.0.1`. An address with a
#' backslash, whitespace or a control character is refused, because the
#' updater would read it differently from how it looks, and so is one with `?` or
#' `#`, since the app adds file names to it.
#'
#' [enable_auto_updates()] calls it for its `url` argument, and
#' [check_update_settings()] for `updates.generic.url`.
#'
#' @param url Value of `updates.generic.url`.
#' @param arg Name of the setting, used in messages.
#' @return `url`, invisibly. Aborts with class `shinytauri_invalid_update_url`
#'   when `url` is not a single `http://` or `https://` address, and warns with
#'   class `shinytauri_insecure_update_url` for `http://` to any other host.
#' @keywords internal
check_generic_update_url <- function(url, arg = "updates.generic.url") {
  if (!is_http_url(url)) {
    cli::cli_abort(c(
      "{.field {arg}} must be an {.val http://} or {.val https://} address.",
      "x" = if (is_nonempty_string(url)) {
        "Found {.val {url}}"
      } else {
        "It is missing or is not a single string."
      },
      "i" = "Set it to the folder that holds {.file latest.json} and the update files."
    ), class = "shinytauri_invalid_update_url")
  }

  if (grepl("[\\\\[:space:][:cntrl:]]", url)) {
    cli::cli_abort(c(
      "{.field {arg}} must not contain a backslash, a space or a control character.",
      "x" = "Found {.val {url}}",
      "i" = "A browser-style URL parser reads a backslash as a slash, so the host can differ from the one you see. Write a space as {.code %20}."
    ), class = "shinytauri_invalid_update_url")
  }

  if (grepl("[?#]", url)) {
    cli::cli_abort(c(
      "{.field {arg}} must be the address of a folder, without {.code ?} or {.code #}.",
      "x" = "Found {.val {url}}",
      "i" = "The app adds {.file latest.json} to it."
    ), class = "shinytauri_invalid_update_url")
  }

  if (grepl("^http://", url, ignore.case = TRUE)) {
    authority <- sub("^[^:]+://", "", url)
    authority <- sub("[/?#].*$", "", authority)
    host <- sub(".*@", "", authority)
    host <- tolower(sub(":[0-9]*$", "", host))
    if (!host %in% c("localhost", "127.0.0.1")) {
      cli::cli_warn(c(
        "{.field {arg}} uses {.val http://} to reach {.val {host}}.",
        "i" = "Use {.val https://} so nobody on the network can change what the app downloads."
      ), class = "shinytauri_insecure_update_url")
    }
  }

  invisible(url)
}

#' Check the update settings a build will use
#'
#' Only while `updates.enabled` is true: the generic provider needs a usable
#' address ([check_generic_update_url()]), and the S3 provider and a private
#' GitHub repository stop, since an app cannot read them. Called from three
#' places: by
#' [validate_config()], so for every [read_config()]; by [build_tauri_app()];
#' and by `build_multi_app()`. The two build functions take a configuration
#' list that may not have come through [read_config()], and check it before
#' any output is deleted. [export()] has already read the configuration, so
#' it muffles the second `http://` warning from its build call.
#'
#' @param config List. The configuration, or `NULL`.
#' @return `config`, invisibly. Aborts with class
#'   `shinytauri_invalid_update_url`,
#'   `shinytauri_unsupported_update_provider` or
#'   `shinytauri_update_private_repository`, and warns with class
#'   `shinytauri_insecure_update_url`.
#' @keywords internal
check_update_settings <- function(config) {
  updates <- config$updates
  if (!isTRUE(updates$enabled)) {
    return(invisible(config))
  }
  if (identical(updates$provider, "generic")) {
    check_generic_update_url(updates$generic$url)
  } else if (identical(updates$provider, "s3")) {
    cli::cli_abort(c(
      "The {.val s3} update provider is not supported yet.",
      "i" = "Set {.field updates.provider} to {.val github} or {.val generic}, or turn updates off."
    ), class = "shinytauri_unsupported_update_provider")
  } else if (isTRUE(updates$github$private)) {
    cli::cli_abort(c(
      "Updates from a private GitHub repository are not supported.",
      "x" = "The app would need a token to read it, and everyone who has the app could take the token out.",
      "i" = "Publish the releases in a public repository, which need not be the one with the code, and set {.field updates.github.private} to {.code false}.",
      "i" = "Or serve the update files yourself with the {.val generic} provider."
    ), class = "shinytauri_update_private_repository")
  }
  invisible(config)
}

#' Check the GitHub repository of the updates
#'
#' Both names go into the addresses that the app reads. Only a build needs
#' them, so [read_config()] does not stop without them.
#'
#' @param config List. The configuration.
#' @param call Environment. The call to name in the error.
#' @return `NULL`, invisibly. Stops with class
#'   `shinytauri_update_repository_invalid` when the provider is GitHub and
#'   `updates.github.owner` or `updates.github.repo` is missing or no name.
#' @keywords internal
check_update_repository <- function(config, call = rlang::caller_env()) {
  if (!identical(config$updates$provider %||% "github", "github")) {
    return(invisible(NULL))
  }
  # YAML reads a name such as 2048 as a number.
  is_name <- function(x) {
    is.atomic(x) && length(x) == 1 && grepl("^[A-Za-z0-9._-]+$", x)
  }
  github <- config$updates$github
  bad <- Filter(function(key) !is_name(github[[key]]), c("owner", "repo"))
  if (length(bad) > 0) {
    fields <- paste0("updates.github.", bad)
    cli::cli_abort(c(
      "Automatic updates from GitHub need {.field {fields}}.",
      "i" = "For {.url https://github.com/me/my-app} the owner is {.val me} and the repository {.val my-app}."
    ), class = "shinytauri_update_repository_invalid", call = call)
  }
  invisible(NULL)
}

#' Run a build call without repeating warnings
#'
#' [export()] wraps its call to [build_tauri_app()] or `build_multi_app()`
#' in this, since its [read_config()] has already warned about an `http://`
#' address for updates, and its [validate_signing_config()] about the signing
#' credentials. Only those two warning classes are muffled.
#'
#' @param expr The build call.
#' @return The value of `expr`.
#' @keywords internal
without_repeated_warnings <- function(expr) {
  muffle <- function(w) invokeRestart("muffleWarning")
  withCallingHandlers(
    expr,
    shinytauri_insecure_update_url = muffle,
    shinytauri_signing_warning = muffle
  )
}
