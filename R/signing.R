# Code signing: the credentials, which come from the environment and from
# `signing` in _shinytauri.yml, the settings they add to tauri.conf.json, and
# the environment of the Tauri CLI. R/sign-macos.R has the macOS signer.

# The variables that name a signing credential, by Tauri's names and by the
# ones electron-builder and shinyelectron use. The Tauri CLI inherits none of
# them: tauri_cli_env() leaves them all out, and adds the ones the build uses.
SIGNING_ENV_VARS <- c(
  # macOS
  "APPLE_CERTIFICATE", "APPLE_CERTIFICATE_PASSWORD", "APPLE_SIGNING_IDENTITY",
  "APPLE_ID", "APPLE_PASSWORD", "APPLE_APP_SPECIFIC_PASSWORD", "APPLE_TEAM_ID",
  "APPLE_API_KEY", "APPLE_API_KEY_ID", "APPLE_API_KEY_PATH", "APPLE_API_ISSUER",
  "APPLE_KEYCHAIN", "APPLE_KEYCHAIN_PROFILE", "APPLE_PROVIDER_SHORT_NAME",
  "CSC_LINK", "CSC_KEY_PASSWORD",
  # Windows. The last four are for sign-windows.ps1.
  "WIN_CSC_LINK", "WIN_CSC_KEY_PASSWORD", "SHINYTAURI_SIGN_CERTIFICATE",
  "SHINYTAURI_SIGN_PASSWORD", "SHINYTAURI_SIGN_TIMESTAMP_URL",
  "SHINYTAURI_SIGN_DESCRIPTION",
  # Linux: the AppImage plugin reads each name with and without LDAI_.
  "GPG_KEY", "SIGN", "SIGN_KEY", "SIGN_ARGS", "LDAI_SIGN", "LDAI_SIGN_KEY",
  "LDAI_SIGN_ARGS", "APPIMAGETOOL_SIGN_PASSPHRASE", "APPIMAGETOOL_FORCE_SIGN",
  "TAURI_SIGNING_RPM_KEY", "TAURI_SIGNING_RPM_KEY_PASSPHRASE",
  # Updates, on every system. The last three are the names of Tauri 1, which
  # the signer still reads.
  "TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PATH",
  "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "TAURI_PRIVATE_KEY",
  "TAURI_PRIVATE_KEY_PATH", "TAURI_PRIVATE_KEY_PASSWORD"
)

# The variables whose values must never be shown. The last is for a
# signing.win.sign_command that signs with Azure.
SECRET_ENV_VARS <- c(
  "APPLE_CERTIFICATE", "APPLE_CERTIFICATE_PASSWORD", "APPLE_PASSWORD",
  "APPLE_APP_SPECIFIC_PASSWORD", "CSC_LINK", "CSC_KEY_PASSWORD",
  "WIN_CSC_LINK", "WIN_CSC_KEY_PASSWORD", "SHINYTAURI_SIGN_PASSWORD",
  "APPIMAGETOOL_SIGN_PASSPHRASE", "TAURI_SIGNING_RPM_KEY",
  "TAURI_SIGNING_RPM_KEY_PASSPHRASE", "TAURI_SIGNING_PRIVATE_KEY",
  "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "TAURI_PRIVATE_KEY",
  "TAURI_PRIVATE_KEY_PASSWORD", "AZURE_CLIENT_SECRET"
)

#' Environment for the Tauri CLI
#'
#' Starts from this session's environment, leaves out every variable of
#' `SIGNING_ENV_VARS`, and adds the given ones. Tauri signs with whatever it
#' finds: an `APPLE_CERTIFICATE` left over from another build would stop an
#' unsigned one, and Apple credentials would send it to Apple's notary.
#'
#' At its debug level the CLI prints the commands it runs, passwords
#' included. So when a secret is in the environment, the level is fixed at 0
#' and `RUST_LOG`, which can raise it too, is left out.
#'
#' @param rust_env Character vector from [rust_subprocess_env()]: `"current"`
#'   and named values, or `NULL`.
#' @param values Named character vector of further values, such as those of
#'   [open_signing()].
#' @return Named character vector, the whole environment for
#'   [processx::run()].
#' @keywords internal
tauri_cli_env <- function(rust_env = NULL, values = character()) {
  # Windows ignores the case of a variable's name.
  key <- if (.Platform$OS.type == "windows") toupper else identity
  current <- Sys.getenv()
  env <- stats::setNames(as.character(current), names(current))
  env <- env[!key(names(env)) %in% SIGNING_ENV_VARS]

  named <- !is.null(names(rust_env)) & nzchar(names(rust_env) %||% "")
  values <- c(rust_env[named], values)
  if (any(SECRET_ENV_VARS %in% c(names(env), names(values)))) {
    values <- c(values, TAURI_CLI_VERBOSITY = "0")
    env <- env[key(names(env)) != "RUST_LOG"]
  }
  c(env[!key(names(env)) %in% key(names(values))], values)
}

#' Hide the secrets in a text
#'
#' @param text Character vector, such as the output of a failed command.
#' @param env Named character vector or `NULL`. The environment the command
#'   ran in, whose secrets can differ from the session's: a key that the
#'   session names by its path, for one.
#' @return `text` with each value of `SECRET_ENV_VARS`, in this session's
#'   environment or in `env`, replaced by `****`.
#' @keywords internal
mask_secrets <- function(text, env = NULL) {
  values <- c(Sys.getenv(SECRET_ENV_VARS), env[names(env) %in% SECRET_ENV_VARS])
  # A certificate or a key can be given as a path, which a message may show.
  is_path <- grepl("CSC_LINK|APPLE_CERTIFICATE$|PRIVATE_KEY$", names(values)) &
    vapply(values, names_a_file, logical(1))
  values <- unname(values[!is_path])
  # Output is often shown line by line, so hide each line of a long key too.
  values <- unique(trimws(c(values, unlist(strsplit(values, "[\r\n]+")))))
  values <- values[nzchar(values)]
  for (value in values[order(nchar(values, "bytes"), decreasing = TRUE)]) {
    text <- gsub(value, "****", text, fixed = TRUE)
  }
  text
}

# The value of the first of these variables that is set. An empty one counts
# as unset, since GitHub Actions gives a missing secret as an empty text.
env_value <- function(vars) {
  values <- Sys.getenv(vars, names = FALSE)
  values <- sub("[\r\n]+$", "", values[nzchar(values)])
  if (length(values) > 0) values[[1]]
}

# Whether a value is the path of a file. The value can be the text of a key,
# so no error or warning may show it: fs stops and R warns when a name or a
# path is too long.
names_a_file <- function(value) {
  is_nonempty_string(value) && nchar(value, "bytes") < 1024 &&
    suppressWarnings(isTRUE(utils::file_test("-f", path.expand(value))))
}

# Whether a value that should be the ID of a key is the key itself, which must
# not reach a command line or a message. No ID is this long.
is_key_text <- function(value) {
  grepl("-----BEGIN", value, fixed = TRUE) || nchar(value, "bytes") > 128
}

# Warn about a signing setting. The second class lets a build that follows
# the checks of export() leave out the same warnings.
warn_signing <- function(message, class, .envir = parent.frame()) {
  cli::cli_warn(message, class = c(class, "shinytauri_signing_warning"),
                .envir = .envir)
}

#' Read the certificate that a variable gives
#'
#' @param vars Named character vector: the variables that can give the
#'   certificate, as a path or as base64 text, each with the variable of its
#'   password.
#' @param call Environment. The call to name in the error.
#' @return `NULL` when none is set. Otherwise a list for the first that is:
#'   `var`, its name; `path`, the absolute path, or `bytes`, the decoded
#'   text; `password`, possibly empty; and `password_var`. Stops with class
#'   `shinytauri_signing_certificate_unreadable` when the value is neither.
#' @keywords internal
signing_certificate <- function(vars, call = rlang::caller_env()) {
  var <- Find(function(var) !is.null(env_value(var)), names(vars))
  if (is.null(var)) {
    return(NULL)
  }
  value <- env_value(var)
  certificate <- list(var = var, password_var = vars[[var]],
                      password = env_value(vars[[var]]) %||% "")
  if (names_a_file(value)) {
    certificate$path <- as.character(fs::path_abs(path.expand(value)))
    return(certificate)
  }
  text <- gsub("[[:space:]]", "", value)
  bytes <- if (grepl("^[A-Za-z0-9+/]+={0,2}$", text)) jsonlite::base64_dec(text)
  # A .p12 file is an ASN.1 sequence. Tauri takes a PEM file too.
  if (length(bytes) == 0 || !(bytes[[1]] == as.raw(0x30) || is_pem(bytes))) {
    cli::cli_abort(c(
      "{.envvar {var}} holds no certificate.",
      "i" = "Set it to the path of a {.file .p12} or {.file .pfx} file, or to the base64 text of one.",
      "i" = "A path is absolute, or relative to the working directory."
    ), class = "shinytauri_signing_certificate_unreadable", call = call)
  }
  certificate$bytes <- bytes
  certificate
}

is_pem <- function(bytes) {
  identical(utils::head(bytes, 11), charToRaw("-----BEGIN "))
}

#' Check the signing settings and credentials
#'
#' Runs the checks of [resolve_signing()], which a signed build runs again
#' before it writes anything. Nothing is written or changed here.
#'
#' @param config List. The effective configuration.
#' @param platform Character string. Target platform ("mac", "win", "linux").
#' @param sign Logical. Whether the build is signed. [export()] and
#'   [app_check()] pass the value their `sign` argument resolves to, which
#'   can turn signing on when `signing.sign` is off. Defaults to
#'   `signing.sign`.
#' @return `NULL`, invisibly. Stops or warns as [resolve_signing()] does.
#' @keywords internal
validate_signing_config <- function(config, platform = NULL,
                                    sign = isTRUE(config$signing$sign)) {
  if (isTRUE(sign)) {
    resolve_signing(config, platform %||% detect_current_platform())
  }
  invisible(NULL)
}

#' Work out how a build is signed
#'
#' Every check that can be made before the build is made here, since Tauri
#' finds most of these problems only after it has compiled the app, and some
#' not at all. The tools, and the identities in the keychain, are looked at
#' only for a build for this system.
#'
#' What is missing stops when the result would be unsigned or the build would
#' fail, and warns otherwise. The errors have the classes
#' * `shinytauri_signing_tool_missing`, for a tool that is not installed;
#' * `shinytauri_signing_certificate_unreadable`, for a certificate that is
#'   neither a file nor base64 text;
#' * `shinytauri_signing_no_identity` and `shinytauri_signing_team_id_missing`
#'   for macOS;
#' * `shinytauri_signing_certificate_missing`,
#'   `shinytauri_config_file_not_found`,
#'   `shinytauri_signing_thumbprint_invalid` and
#'   `shinytauri_signing_command_invalid` for Windows;
#' * `shinytauri_signing_gpg_key_missing` and
#'   `shinytauri_signing_rpm_key_missing` for Linux.
#'
#' The warnings all have class `shinytauri_signing_warning`, and one of
#' * `shinytauri_signing_notarize_incomplete`,
#'   `shinytauri_signing_notarize_skipped` and
#'   `shinytauri_signing_keychain_profile` for macOS;
#' * `shinytauri_signing_password_missing` for Windows;
#' * `shinytauri_signing_deb_unsigned` for Linux.
#'
#' @param config List. The effective configuration.
#' @param platform Character. The target platform.
#' @param call Environment. The call to name in the errors.
#' @return A list for [open_signing()]: `platform`; `conf`, what
#'   [tauri_conf()] adds to `tauri.conf.json`; `env`, a named character
#'   vector for [tauri_cli_env()]; and what the platform's certificate needs.
#' @keywords internal
resolve_signing <- function(config, platform, call = rlang::caller_env()) {
  signing <- switch(platform,
    mac = resolve_mac_signing(config, call = call),
    win = resolve_windows_signing(config, call = call),
    linux = resolve_linux_signing(config, build_bundles("linux", config), call = call)
  )
  c(list(platform = platform), signing)
}

#' How a Windows build is signed
#'
#' By the first of these that is set:
#' * `signing.win.sign_command`, a command of the user's own, as Tauri's
#'   `signCommand`.
#' * `signing.win.certificate_thumbprint`, a certificate in the Windows
#'   certificate store, which Tauri signs with itself.
#' * `signing.win.certificate_file`, then `WIN_CSC_LINK`, then `CSC_LINK`: a
#'   certificate file. Tauri cannot read one, so its `signCommand` runs
#'   `sign-windows.ps1`, which takes the path, the password and the timestamp
#'   server from the environment. Tauri writes the command into the script of
#'   the installer, so it holds none of them.
#'
#' @param config List. The effective configuration.
#' @param call Environment. The call to name in the errors.
#' @return A list as [resolve_signing()] describes, with `certificate` for a
#'   certificate file.
#' @keywords internal
resolve_windows_signing <- function(config, call = rlang::caller_env()) {
  win <- config$signing$win
  signtool <- if (identical(detect_current_platform(), "win")) find_signtool()
  env <- c(TAURI_WINDOWS_SIGNTOOL_PATH = signtool)

  if (!is.null(win$sign_command)) {
    # The command may read the certificate's variables itself.
    vars <- c("WIN_CSC_LINK", "WIN_CSC_KEY_PASSWORD", "CSC_LINK", "CSC_KEY_PASSWORD")
    own <- Sys.getenv(vars)
    command <- check_sign_command(win$sign_command, call = call)
    return(list(conf = list(windows = list(signCommand = command)),
                env = c(env, own[nzchar(own)])))
  }

  if (identical(detect_current_platform(), "win") && is.null(signtool)) {
    abort_no_signtool(call = call)
  }
  timestamp_url <- win$timestamp_url %||% SHINYTAURI_DEFAULTS$signing$win$timestamp_url

  if (!is.null(win$certificate_thumbprint)) {
    thumbprint <- check_thumbprint(win$certificate_thumbprint, call = call)
    return(list(conf = list(windows = list(certificateThumbprint = thumbprint,
                                           timestampUrl = timestamp_url,
                                           tsp = TRUE)),
                env = env))
  }

  passwords <- c("WIN_CSC_KEY_PASSWORD", "CSC_KEY_PASSWORD")
  if (!is.null(win$certificate_file)) {
    check_config_certificate(config, call = call)
    certificate <- list(path = as.character(fs::path_abs(path.expand(win$certificate_file))))
  } else {
    certificate <- signing_certificate(
      c(WIN_CSC_LINK = passwords[[1]], CSC_LINK = passwords[[2]]), call = call
    )
  }
  if (is.null(certificate)) {
    cli::cli_abort(c(
      "Signing a Windows build needs a certificate.",
      "i" = "Set {.field signing.win.certificate_file}, {.envvar WIN_CSC_LINK} or {.envvar CSC_LINK} to a {.file .pfx} file.",
      "i" = "For a certificate in the Windows certificate store, set {.field signing.win.certificate_thumbprint}.",
      "i" = "For one in the cloud or on a token, set {.field signing.win.sign_command}."
    ), class = "shinytauri_signing_certificate_missing", call = call)
  }
  password <- env_value(passwords)
  if (is.null(password)) {
    warn_signing(c(
      "The Windows certificate has no password, so signing fails if it needs one.",
      "i" = "Set {.envvar WIN_CSC_KEY_PASSWORD} or {.envvar CSC_KEY_PASSWORD}."
    ), class = "shinytauri_signing_password_missing")
  }
  command <- list(
    cmd = "powershell",
    args = I(c("-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
               "-File", "sign-windows.ps1", "%1"))
  )
  list(
    conf = list(windows = list(signCommand = command)),
    env = c(env, SHINYTAURI_SIGN_CERTIFICATE = certificate$path,
            SHINYTAURI_SIGN_PASSWORD = password,
            SHINYTAURI_SIGN_TIMESTAMP_URL = timestamp_url),
    certificate = certificate
  )
}

abort_no_signtool <- function(call = rlang::caller_env()) {
  abort_signing_tool(
    "signtool.exe",
    "Install the Windows SDK, or set {.envvar TAURI_WINDOWS_SIGNTOOL_PATH} to the tool's path.",
    call = call
  )
}

#' Complete the signing of a Windows build in its project
#'
#' Tauri asks signtool whether each `.exe` and `.dll` file in `resources/` is
#' signed already, also when `signing.win.sign_command` signs them. It would
#' stop for a missing signtool only after it has compiled the app.
#'
#' @param output_dir Character. The Tauri project directory.
#' @param signing List from [open_signing()].
#' @param product_name Character. The app's name, which Windows shows with the
#'   signature.
#' @param call Environment. The call to name in the error.
#' @return `signing`, with what `sign-windows.ps1` needs when that signs the
#'   app. Stops with class `shinytauri_signing_tool_missing`.
#' @keywords internal
prepare_windows_signing <- function(output_dir, signing, product_name,
                                    call = rlang::caller_env()) {
  if (!"TAURI_WINDOWS_SIGNTOOL_PATH" %in% names(signing$env) &&
      length(fs::dir_ls(fs::path(output_dir, "resources"), all = TRUE, recurse = TRUE,
                        type = "file", regexp = "[.](exe|dll)$")) > 0) {
    abort_no_signtool(call = call)
  }
  if (!is.null(signing$certificate)) {
    fs::file_copy(system.file("tauri", "sign-windows.ps1", package = "shinytauri", mustWork = TRUE),
                  fs::path(output_dir, "src-tauri", "sign-windows.ps1"), overwrite = TRUE)
    signing$env[["SHINYTAURI_SIGN_DESCRIPTION"]] <- product_name
  }
  signing
}

#' Check a Windows signing command
#'
#' @param command The `signing.win.sign_command` setting: one text, which
#'   Tauri splits at each space, or a list of `cmd` and `args`.
#' @param call Environment. The call to name in the error.
#' @return The command as Tauri's `signCommand`. Stops with class
#'   `shinytauri_signing_command_invalid` when it has no argument `%1`, which
#'   Tauri replaces with the file to sign.
#' @keywords internal
check_sign_command <- function(command, call = rlang::caller_env()) {
  if (is_nonempty_string(command)) {
    args <- strsplit(command, " ", fixed = TRUE)[[1]][-1]
  } else if (is.list(command) && is_nonempty_string(command$cmd)) {
    args <- as.character(unlist(command$args))
    command <- list(cmd = command$cmd, args = I(args))
  } else {
    args <- character(0)
  }
  if (!"%1" %in% args) {
    cli::cli_abort(c(
      "{.field signing.win.sign_command} must be a command with the argument {.code %1}.",
      "i" = "Tauri puts the path of each file to sign there.",
      "i" = "Write it as one text, or as {.field cmd} and {.field args} when an argument has a space."
    ), class = "shinytauri_signing_command_invalid", call = call)
  }
  command
}

# The certificate's SHA-1 hash as Windows shows it, with spaces and sometimes
# a hidden character in front, without either.
check_thumbprint <- function(thumbprint, call = rlang::caller_env()) {
  hash <- if (is_nonempty_string(thumbprint)) {
    toupper(gsub("[^0-9A-Fa-f]", "", thumbprint))
  }
  if (!identical(nchar(hash), 40L)) {
    cli::cli_abort(c(
      "{.field signing.win.certificate_thumbprint} is not the SHA-1 hash of a certificate.",
      "i" = "It has 40 digits and letters from A to F. Write it in quotes."
    ), class = "shinytauri_signing_thumbprint_invalid", call = call)
  }
  hash
}

#' How a Linux build is signed
#'
#' Only with `signing.linux.gpg_sign`, and only by environment variables. An
#' AppImage is signed with the key that `GPG_KEY` names in GnuPG's keyring,
#' and the build fails when that fails. An rpm is signed with the key in
#' `TAURI_SIGNING_RPM_KEY`. Tauri cannot sign a deb.
#'
#' @param config List. The effective configuration.
#' @param bundles Character vector. The bundles, from [build_bundles()].
#' @param call Environment. The call to name in the errors.
#' @return A list as [resolve_signing()] describes.
#' @keywords internal
resolve_linux_signing <- function(config, bundles, call = rlang::caller_env()) {
  if (!isTRUE(config$signing$linux$gpg_sign)) {
    return(list(env = character()))
  }
  env <- character()
  if ("appimage" %in% bundles) {
    key <- env_value("GPG_KEY")
    # The key itself must not reach a command line.
    if (is.null(key) || is_key_text(key)) {
      cli::cli_abort(c(
        "Signing the AppImage needs the ID of a GnuPG key in {.envvar GPG_KEY}.",
        "i" = "{.code gpg --list-secret-keys} shows the keys that can sign."
      ), class = "shinytauri_signing_gpg_key_missing", call = call)
    }
    if (identical(detect_current_platform(), "linux")) {
      if (!nzchar(Sys.which("gpg"))) {
        abort_signing_tool("gpg", "Install GnuPG with your package manager.", call = call)
      }
      if (run_command_safe("gpg", c("--batch", "--list-secret-keys", key))$status != 0) {
        cli::cli_abort(c(
          "GnuPG has no secret key {.val {key}}, which {.envvar GPG_KEY} names.",
          "i" = "Import it with {.code gpg --import}."
        ), class = "shinytauri_signing_gpg_key_missing", call = call)
      }
    }
    env <- c(env, SIGN = "1", SIGN_KEY = key, APPIMAGETOOL_FORCE_SIGN = "1",
             APPIMAGETOOL_SIGN_PASSPHRASE = env_value("APPIMAGETOOL_SIGN_PASSPHRASE"))
  }
  if ("rpm" %in% bundles) {
    key <- env_value("TAURI_SIGNING_RPM_KEY")
    if (is.null(key)) {
      cli::cli_abort(c(
        "Signing the rpm needs the private key in {.envvar TAURI_SIGNING_RPM_KEY}.",
        "i" = "{.code gpg --armor --export-secret-keys} writes it."
      ), class = "shinytauri_signing_rpm_key_missing", call = call)
    }
    env <- c(env, TAURI_SIGNING_RPM_KEY = key,
             TAURI_SIGNING_RPM_KEY_PASSPHRASE = env_value("TAURI_SIGNING_RPM_KEY_PASSPHRASE"))
  }
  if ("deb" %in% bundles) {
    warn_signing(c(
      "The deb stays unsigned: Tauri cannot sign one.",
      "i" = "A deb is usually trusted through the repository that serves it."
    ), class = "shinytauri_signing_deb_unsigned")
  }
  list(env = env)
}

abort_signing_tool <- function(tool, hint, call = rlang::caller_env()) {
  cli::cli_abort(c("Signing needs {.code {tool}}, which was not found.", "i" = hint),
                 class = "shinytauri_signing_tool_missing", call = call)
}

#' Make a build's signing credentials ready to use
#'
#' A certificate given as base64 text becomes a file in a private folder of
#' the session's temporary folder. On macOS the certificate goes into a
#' temporary keychain there ([create_signing_keychain()]), so that both R and
#' Tauri find its identity. Call [close_signing()] when the build ends,
#' however it ends. A build that was killed could not, so on macOS this first
#' removes what such a build left ([remove_leftover_keychains()]).
#'
#' @param signing List from [resolve_signing()], or `NULL` for an unsigned
#'   build.
#' @param verbose Logical. Whether to say what signs the build.
#' @return `signing` with `conf` and `env` completed, and with `dir`, the
#'   private folder, when there is one. `NULL` for an unsigned build.
#' @keywords internal
open_signing <- function(signing, verbose = TRUE) {
  if (is.null(signing)) {
    return(NULL)
  }
  if (signing$platform == "mac") {
    remove_leftover_keychains()
  }
  if (!is.null(signing$certificate)) {
    opened <- FALSE
    signing$dir <- tempfile(sprintf("shinytauri-signing-%d-", Sys.getpid()))
    on.exit(if (!opened) close_signing(signing), add = TRUE)
    dir.create(signing$dir, mode = "0700")
    if (!is.null(signing$certificate$bytes)) {
      path <- file.path(signing$dir, "certificate.p12")
      file.create(path)
      Sys.chmod(path, "0600")
      writeBin(signing$certificate$bytes, path)
      signing$certificate$path <- path
    }
    if (signing$platform == "mac") {
      signing$keychain <- file.path(normalizePath(signing$dir),
                                    paste0(basename(signing$dir), ".keychain-db"))
      signing$identity <- create_signing_keychain(signing$keychain, signing$certificate,
                                                  signing$wanted)
    } else {
      signing$env[["SHINYTAURI_SIGN_CERTIFICATE"]] <- signing$certificate$path
    }
    opened <- TRUE
  }

  if (!is.null(signing$identity)) {
    # The name is for people. The hash picks one of two certificates that
    # have the same name, as after a renewal.
    signing$conf <- list(macOS = list(signingIdentity = signing$wanted %||% signing$identity$name))
    signing$env <- c(signing$env, APPLE_SIGNING_IDENTITY = signing$identity$hash)
  }
  if (verbose) {
    if (!is.null(signing$identity)) {
      cli::cli_alert_info("Signing with {.val {signing$identity$name}}")
      if (!any(c("APPLE_PASSWORD", "APPLE_API_KEY") %in% names(signing$env))) {
        cli::cli_alert_info("Not notarizing the app: no credentials for Apple's notary service are set")
      }
    } else if (signing$platform == "linux" && length(signing$env) == 0) {
      cli::cli_alert_info("A Linux build is signed only with {.field signing.linux.gpg_sign}")
    }
  }
  signing
}

#' Delete what open_signing() made
#'
#' @param signing List from [open_signing()], or `NULL`.
#' @return `NULL`, invisibly. Warns with class
#'   `shinytauri_signing_keychain_left` when the temporary keychain cannot be
#'   removed.
#' @keywords internal
close_signing <- function(signing) {
  if (!is.null(signing$keychain)) {
    remove_signing_keychain(signing$keychain)
  }
  if (!is.null(signing$dir)) {
    unlink(signing$dir, recursive = TRUE, expand = FALSE)
  }
  invisible(NULL)
}
