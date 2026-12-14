# The key pair that signs updates. An app installs only an update that is
# signed with the private key of the public key it was built with. Tauri keeps
# both keys, and each signature, as the base64 text of a minisign file.

# The files that make a folder an app, whose other files go into the build.
APP_FILES <- c("_shinytauri.yml", "app.R", "server.R", "ui.R", "app.py")

#' Make the key pair that signs updates
#'
#' Automatic updates need a key pair. The private key signs each update during
#' the build. The public key goes into the app, which installs only updates
#' that the private key signed.
#'
#' @section Keep the private key safe:
#' * Use one key pair per app. An app accepts any update signed with its key,
#'   so with a shared key one app could be replaced by another.
#' * Keep the private key and its password. Without them no one can sign an
#'   update that the installed apps accept, and those apps can no longer be
#'   updated. Their users have to install a new version by hand.
#' * Keep the private key out of the app folder and out of git. Whoever has it
#'   can send an update to every user of the app.
#'
#' @section Using the keys:
#' 1. Give the public key to [enable_auto_updates()], or write its text, or the
#'    path of the `.pub` file, as `updates.pubkey` in `_shinytauri.yml`. The
#'    public key is not a secret.
#' 2. Before a build, set the environment variable `TAURI_SIGNING_PRIVATE_KEY`
#'    to the private key's text or to the path of its file, and
#'    `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` to its password. On GitHub Actions
#'    both are secrets of the repository.
#'
#' @param path Character string. The file to write the private key to, such as
#'   `"~/.tauri/my-app.key"`. The public key goes beside it, with `.pub` added
#'   to the name. Missing folders are created. Neither file may exist yet.
#'   A file in the folder of a Shiny app is refused, since the build would copy
#'   it into the app, and so is one in a git repository that does not ignore it.
#' @param password Character string or `NULL`. The password that protects the
#'   private key. `NULL`, the default, uses the value of
#'   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, which a build reads too and which
#'   keeps the password out of your scripts. When that is unset as well, the
#'   private key has no password. Prefer the variable: a password typed in the
#'   call stays in your script or in R's history. While the key is made, the
#'   password is on the command line of the Tauri CLI, which other users of this
#'   computer can see.
#' @param verbose Logical. Whether to show the public key and what to do with
#'   the two keys. Default `TRUE`.
#'
#' @return The public key's text, invisibly, for the `pubkey` argument of
#'   [enable_auto_updates()]. Stops with class
#'   * `shinytauri_update_key_exists` when a file is there already;
#'   * `shinytauri_update_key_in_app` or `shinytauri_update_key_not_ignored`
#'     when the folder is not a safe place for the private key;
#'   * `shinytauri_update_key_failed` when the Tauri CLI fails.
#'
#' @examplesIf interactive()
#' key <- generate_update_keys("~/.tauri/my-app.key")
#' enable_auto_updates("path/to/app", owner = "me", repo = "my-app", pubkey = key)
#'
#' @seealso [enable_auto_updates()]
#' @export
generate_update_keys <- function(path, password = NULL, verbose = TRUE) {
  # An error keeps this call as it was typed, so maybe with the password, and
  # Rscript prints it in the backtrace. Name the call without its arguments, and
  # start the backtrace below it.
  call <- quote(generate_update_keys())
  rlang::local_options(rlang_trace_top_env = rlang::current_env())

  if (!is_nonempty_string(path) || grepl("\\.pub$", path)) {
    cli::cli_abort(c(
      "{.arg path} must be the file to write the private key to.",
      "i" = "Such as {.file ~/.tauri/my-app.key}. The public key goes into {.file ~/.tauri/my-app.key.pub}."
    ), class = "shinytauri_update_key_path_invalid", call = call)
  }
  if (is.null(password)) {
    password <- env_value("TAURI_SIGNING_PRIVATE_KEY_PASSWORD")
  } else if (!is_nonempty_string(password)) {
    cli::cli_abort("{.arg password} must be a single text that is not empty, or {.code NULL}.",
                   class = "shinytauri_update_key_password_invalid", call = call)
  }

  path <- as.character(fs::path_abs(path.expand(path)))
  public <- paste0(path, ".pub")
  existing <- Filter(file.exists, c(path, public))
  if (length(existing) > 0) {
    cli::cli_abort(c(
      "{.file {existing}} {?exists/exist} already.",
      "i" = "A key is never overwritten, since apps built with it could no longer be updated.",
      "i" = "Choose another {.arg path}, with one key pair per app."
    ), class = "shinytauri_update_key_exists", call = call)
  }
  check_update_key_place(path, call = call)

  cli <- ensure_tauri_cli(verbose)
  if (!dir.exists(dirname(path))) {
    dir.create(dirname(path), recursive = TRUE, mode = "0700")
  }
  # `--ci` keeps the CLI from asking for a password. It takes one only here.
  result <- tryCatch(
    run_update_signer(cli, c(
      "signer", "generate", "--ci", "-w", path,
      if (!is.null(password)) paste0("--password=", password)
    ), env = tauri_cli_env()),
    error = function(e) list(stderr = conditionMessage(e))
  )
  made <- isTRUE(result$status == 0) && file.exists(path) && file.exists(public)
  key <- if (made) read_key_file(public)
  if (is.null(minisign_key_number(key, "Ed"))) {
    cli::cli_abort(c(
      "The Tauri CLI could not make the key pair.",
      local_r_output_bullets(
        mask_secrets(result$stderr, c(TAURI_SIGNING_PRIVATE_KEY_PASSWORD = password)),
        "Last lines of its output:", n = 10
      )
    ), class = "shinytauri_update_key_failed", call = call)
  }
  Sys.chmod(path, "0600")

  if (verbose) {
    cli::cli_alert_success("Wrote the private key to {.file {path}} and the public key to {.file {public}}")
    cli::cli_alert_info("Give the public key to {.fn enable_auto_updates}, or set {.field updates.pubkey} in {.file {CONFIG_FILENAME}} to it:")
    cli::cli_verbatim(key)
    cli::cli_alert_info("Before a build, set {.envvar TAURI_SIGNING_PRIVATE_KEY} to the private key or its path{if (!is.null(password)) ', and TAURI_SIGNING_PRIVATE_KEY_PASSWORD to its password'}")
    cli::cli_alert_warning("Keep a copy of the private key{if (!is.null(password)) ' and its password'} in a safe place. Without it, installed apps can no longer be updated.")
  }
  invisible(key)
}

#' Check that a folder is a safe place for a private key
#'
#' The build copies an app folder's files into the app, and a key in a git
#' repository is one commit away from being public. Links are followed, so a
#' link into such a folder counts as the folder.
#'
#' @param path Character. The absolute path of the private key to write.
#' @param call Environment. The call to name in the errors.
#' @return `NULL`, invisibly. Stops with class `shinytauri_update_key_in_app`
#'   in the folder of a Shiny app or below it, and with class
#'   `shinytauri_update_key_not_ignored` in a git repository, unless git says
#'   that it ignores the file.
#' @keywords internal
check_update_key_place <- function(path, call = rlang::caller_env()) {
  written <- Filter(dir.exists, folder_and_parents(dirname(path)))
  if (length(written) == 0) {
    return(invisible(NULL))
  }
  folder <- as.character(fs::path_real(written[[1]]))
  folders <- folder_and_parents(folder)

  for (app in folders) {
    if (any(file.exists(file.path(app, APP_FILES)))) {
      cli::cli_abort(c(
        "{.file {path}} is in the app folder {.path {app}}.",
        "i" = "The build copies that folder's files into the app, and the private key must stay out of it.",
        "i" = "Choose a folder of your own, such as {.path ~/.tauri}."
      ), class = "shinytauri_update_key_in_app", call = call)
    }
  }

  repository <- Find(function(dir) file.exists(file.path(dir, ".git")), folders)
  if (is.null(repository)) {
    return(invisible(NULL))
  }
  file <- file.path(folder, fs::path_rel(path, written[[1]]))
  ignored <- run_command_safe("git", c("-C", folder, "check-ignore", "--quiet", "--", file))
  if (!isTRUE(ignored$status == 0)) {
    cli::cli_abort(c(
      "{.file {path}} is in the git repository {.path {repository}}, which does not ignore it.",
      "i" = "Choose a folder outside the repository, such as {.path ~/.tauri}, or add the file to {.file .gitignore} first."
    ), class = "shinytauri_update_key_not_ignored", call = call)
  }
  invisible(NULL)
}

# The start of the text of every private key that Tauri makes: the first line
# of the file, in base64.
UPDATE_KEY_START <- "dW50cnVzdGVkIGNvbW1lbnQ6IHJzaWduIGVuY3J5cHRlZCBzZWNyZXQga2V5"

#' Find the private update keys in a folder
#'
#' Looks into the files, and follows links as the copy of an app does, so it
#' does not matter what a key's file is called, how `TAURI_SIGNING_PRIVATE_KEY`
#' spells its path, or whether the key is a line of a file such as `.Renviron`.
#' A file over 1 MB is data and is not read.
#'
#' @param dir Character. The folder.
#' @return The paths of the files that hold a private key.
#' @keywords internal
update_key_files <- function(dir) {
  files <- list.files(dir, all.files = TRUE, recursive = TRUE, full.names = TRUE)
  size <- file.size(files)
  # A link to nothing has no size, and a key has more than 200 characters.
  files <- files[!is.na(size) & size > 200 & size <= 1e6]
  holds_key <- function(file) {
    bytes <- tryCatch(suppressWarnings(readBin(file, "raw", file.size(file))),
                      error = function(e) raw())
    start <- grepRaw(UPDATE_KEY_START, bytes, fixed = TRUE)
    if (length(start) == 0) {
      return(length(bytes) > 0 && is_update_key(read_key_file(file)))
    }
    # A text about keys can have the start alone.
    rest <- bytes[seq(start, min(start + 199, length(bytes)))]
    length(rest) == 200 && length(grepRaw("[^A-Za-z0-9+/=]", rest)) == 0
  }
  files[vapply(files, holds_key, logical(1))]
}

#' Stop when a folder of an app holds a private update key
#'
#' The build copies the folder whole, with updates on or off, so the key would
#' be in every installed app.
#'
#' @param dir Character. The app's folder.
#' @param call Environment. The call to name in the error.
#' @return `NULL`, invisibly. Stops with class `shinytauri_update_key_in_app`.
#' @keywords internal
check_no_update_key <- function(dir, call = rlang::caller_env()) {
  files <- update_key_files(dir)
  if (length(files) > 0) {
    cli::cli_abort(c(
      "{.file {files}} {?holds/hold} a private update key, and the build would copy it into the app.",
      "x" = "Whoever has the key can send an update to every user of the app.",
      "i" = "Move the key to a folder of your own, such as {.path ~/.tauri}, and set {.envvar TAURI_SIGNING_PRIVATE_KEY} to its new path.",
      "i" = "If an app with the key in it is out already, make a new pair with {.fn generate_update_keys}."
    ), class = "shinytauri_update_key_in_app", call = call)
  }
  invisible(NULL)
}

# A folder and the folders it is in, the innermost first.
folder_and_parents <- function(dir) {
  while (dirname(dir[[length(dir)]]) != dir[[length(dir)]]) {
    dir <- c(dir, dirname(dir[[length(dir)]]))
  }
  dir
}

#' Run the signer of the Tauri CLI
#'
#' The one place that runs `cargo-tauri signer`, so tests replace it.
#'
#' @param cli Character. Path to `cargo-tauri`, from [ensure_tauri_cli()].
#' @param args Character vector. The arguments.
#' @param env Named character vector. The environment, from
#'   [tauri_cli_env()].
#' @return The [processx::run()] result, whatever the exit status.
#' @keywords internal
run_update_signer <- function(cli, args, env) {
  processx::run(cli, args, env = env, error_on_status = FALSE, timeout = 120)
}

# A text without spaces and line breaks, read as bytes since a file can hold
# anything.
without_spaces <- function(text) {
  gsub("[[:space:]]", "", text, useBytes = TRUE)
}

# The bytes of a base64 text, or NULL for any other value.
decode_base64 <- function(text) {
  text <- if (is_nonempty_string(text)) without_spaces(text) else ""
  if (!grepl("^[A-Za-z0-9+/]+={0,2}$", text, useBytes = TRUE)) {
    return(NULL)
  }
  tryCatch(jsonlite::base64_dec(text), error = function(e) NULL)
}

# The bytes that the second line of a minisign file holds, given the file as
# Tauri keeps it. NULL for any other value.
minisign_bytes <- function(text) {
  bytes <- decode_base64(text)
  if (length(bytes) == 0 || any(bytes == as.raw(0))) {
    return(NULL)
  }
  lines <- strsplit(rawToChar(bytes), "\r?\n", useBytes = TRUE)[[1]]
  if (length(lines) < 2 || !startsWith(lines[[1]], "untrusted comment:")) {
    return(NULL)
  }
  decode_base64(lines[[2]])
}

# The number that minisign gives a key pair, as hex digits, from a public key
# (`algorithm` "Ed") or a signature ("ED"). NULL when `text` is not one.
minisign_key_number <- function(text, algorithm) {
  bytes <- minisign_bytes(text)
  size <- c(Ed = 42L, ED = 74L)[[algorithm]]
  if (length(bytes) != size || !identical(bytes[1:2], charToRaw(algorithm))) {
    return(NULL)
  }
  paste(bytes[3:10], collapse = "")
}

# Whether a text is a private key as Tauri keeps it.
is_update_key <- function(text) {
  bytes <- minisign_bytes(text)
  length(bytes) == 158 && identical(bytes[1:2], charToRaw("Ed"))
}

# The text of a key file or a signature. Any other file gives some text that
# is neither.
read_key_file <- function(path) {
  bytes <- readBin(path.expand(path), "raw", 4096)
  if (any(bytes == as.raw(0))) "" else without_spaces(rawToChar(bytes))
}

#' Read the public key of the updates
#'
#' @param value The `updates.pubkey` setting: the key's text, or the path of
#'   its `.pub` file.
#' @param base_dir Character. The folder that a relative path starts from.
#' @param arg Character. The name of the setting, for the error.
#' @param call Environment. The call to name in the error.
#' @return The key's text on one line. Stops with class
#'   `shinytauri_update_pubkey_invalid` when there is no public key, and with
#'   class `shinytauri_update_pubkey_private` as well for a private key. Neither
#'   error shows the value.
#' @keywords internal
read_update_pubkey <- function(value, base_dir, arg = "updates.pubkey",
                               call = rlang::caller_env()) {
  is_public <- function(text) !is.null(minisign_key_number(text, "Ed"))
  text <- value
  # A key comes first: fs stops for a path that is too long, and on Windows a
  # key below a folder is one.
  if (is_nonempty_string(value) && !is_public(value) && !is_update_key(value)) {
    path <- tryCatch(resolve_config_path(value, base_dir), error = function(e) NULL)
    if (names_a_file(path)) text <- read_key_file(path)
  }
  if (is_public(text)) {
    return(without_spaces(text))
  }
  private <- is_update_key(text)
  cli::cli_abort(c(
    if (private) {
      c("{.field {arg}} holds a private key instead of the public key.",
        "i" = "The public key is in the {.file .pub} file beside the private key.",
        "i" = "If others may have seen the private key, make a new pair.")
    } else {
      c("{.field {arg}} is neither a public key nor the path of its file.",
        "i" = "A path is absolute, or relative to {.path {base_dir}}.")
    },
    "i" = "{.fn generate_update_keys} makes a key pair and shows the public key."
  ), class = c(if (private) "shinytauri_update_pubkey_private", "shinytauri_update_pubkey_invalid"),
  call = call)
}

#' Read the public key that a configuration names
#'
#' [export()] calls this with the app directory, as the build no longer knows
#' where `_shinytauri.yml` was. Without updates, or without a key, the
#' configuration stays as it is, since only a build needs the key.
#'
#' @param config List. The effective configuration.
#' @inheritParams read_update_pubkey
#' @return `config`, with the key's text in `updates$pubkey`.
#' @keywords internal
resolve_update_pubkey <- function(config, base_dir, call = rlang::caller_env()) {
  if (isTRUE(config$updates$enabled) && !is.null(config$updates$pubkey)) {
    config$updates$pubkey <- read_update_pubkey(config$updates$pubkey, base_dir, call = call)
  }
  config
}

#' Work out what a build with updates needs
#'
#' Tauri looks for the private key only after it has compiled the app, so this
#' looks first. [export()] calls it too, before it converts the app.
#'
#' @param config List. The effective configuration. A path in `updates.pubkey`
#'   is relative to the working directory.
#' @param call Environment. The call to name in the errors.
#' @return `NULL` when updates are off. Otherwise a list: `pubkey`, the public
#'   key's text, and `env`, the private key and its password for
#'   [tauri_cli_env()]. Stops with class
#'   `shinytauri_update_repository_invalid`,
#'   `shinytauri_update_pubkey_missing`, `shinytauri_update_pubkey_invalid`,
#'   `shinytauri_update_key_missing` or `shinytauri_update_key_unreadable`.
#' @keywords internal
resolve_updates <- function(config, call = rlang::caller_env()) {
  if (!isTRUE(config$updates$enabled)) {
    return(NULL)
  }
  check_update_repository(config, call = call)
  if (is.null(config$updates$pubkey)) {
    cli::cli_abort(c(
      "Automatic updates need a key pair that signs them, and {.field updates.pubkey} is not set.",
      "i" = "Make one with {.fn generate_update_keys}, and set {.field updates.pubkey} to the public key.",
      "i" = "To build without updates, call {.fn disable_auto_updates} or set {.field updates.enabled} to {.code false}."
    ), class = "shinytauri_update_pubkey_missing", call = call)
  }
  pubkey <- resolve_update_pubkey(config, getwd(), call = call)$updates$pubkey

  value <- env_value(c("TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PATH"))
  if (is.null(value)) {
    cli::cli_abort(c(
      "Automatic updates need the private key that signs them.",
      "i" = "Set {.envvar TAURI_SIGNING_PRIVATE_KEY} to the key's text or the path of its file.",
      "i" = "{.fn generate_update_keys} makes a key pair."
    ), class = "shinytauri_update_key_missing", call = call)
  }
  key <- if (names_a_file(value)) read_key_file(value) else value
  if (!is_update_key(key)) {
    cli::cli_abort(c(
      "{.envvar TAURI_SIGNING_PRIVATE_KEY} holds neither a private key nor the path of its file.",
      "i" = "A path is absolute, or relative to the working directory.",
      "i" = "{.fn generate_update_keys} makes a key pair."
    ), class = "shinytauri_update_key_unreadable", call = call)
  }
  list(
    pubkey = pubkey,
    # Without the second variable the CLI would ask for a password.
    env = c(
      TAURI_SIGNING_PRIVATE_KEY = without_spaces(key),
      TAURI_SIGNING_PRIVATE_KEY_PASSWORD = env_value("TAURI_SIGNING_PRIVATE_KEY_PASSWORD") %||% ""
    )
  )
}

#' Check that the private key can sign for the public key
#'
#' Signs a small file. A wrong password would fail the build only once the app
#' is compiled, and Tauri only warns when the two keys do not belong together:
#' the installed apps would then refuse every update.
#'
#' @param updates List from [resolve_updates()].
#' @param cli Character. Path to `cargo-tauri`, from [ensure_tauri_cli()].
#' @param call Environment. The call to name in the errors.
#' @return `NULL`, invisibly. Stops with class `shinytauri_update_key_refused`
#'   when the key cannot sign, and with class `shinytauri_update_key_mismatch`
#'   when it belongs to another public key.
#' @keywords internal
check_update_key <- function(updates, cli, call = rlang::caller_env()) {
  dir <- tempfile("shinytauri-update-key-")
  dir.create(dir)
  on.exit(unlink(dir, recursive = TRUE), add = TRUE)
  file <- file.path(dir, "test.txt")
  signature <- paste0(file, ".sig")
  writeLines("test", file)

  result <- run_update_signer(cli, c("signer", "sign", file),
                              env = tauri_cli_env(values = updates$env))
  number <- if (file.exists(signature)) {
    minisign_key_number(read_key_file(signature), "ED")
  }
  if (!isTRUE(result$status == 0) || is.null(number)) {
    cli::cli_abort(c(
      "The private key in {.envvar TAURI_SIGNING_PRIVATE_KEY} cannot sign the updates.",
      local_r_output_bullets(mask_secrets(result$stderr, updates$env),
                             "Last lines of the Tauri CLI's output:", n = 5),
      "i" = "Check its password in {.envvar TAURI_SIGNING_PRIVATE_KEY_PASSWORD}."
    ), class = "shinytauri_update_key_refused", call = call)
  }
  if (!identical(number, minisign_key_number(updates$pubkey, "Ed"))) {
    cli::cli_abort(c(
      "{.envvar TAURI_SIGNING_PRIVATE_KEY} and {.field updates.pubkey} are not a key pair.",
      "x" = "The app would refuse every update.",
      "i" = "Set the private key that was made with the public key in {.file {CONFIG_FILENAME}}."
    ), class = "shinytauri_update_key_mismatch", call = call)
  }
  invisible(NULL)
}
