# The macOS side of code signing. Tauri signs the app and its binary, but not
# the programs and libraries under Contents/Resources, so R signs those
# before the build. A certificate from a file is kept in a temporary keychain.

# What a program of the bundled runtime may do under the hardened runtime.
# R's start script can pass its library path in a DYLD_ variable. Packages make
# code as they run. Without a Team ID, as in a self-signed certificate,
# library validation refuses to load even the runtime's own libraries, and
# with one it refuses any library that the user installs.
RUNTIME_ENTITLEMENTS <- paste0("com.apple.security.cs.", c(
  "allow-dyld-environment-variables", "allow-jit",
  "allow-unsigned-executable-memory", "disable-library-validation"
))

# A tool that macOS comes with, by its full path: another program of the same
# name can come first on PATH, such as conda's codesign.
apple_tool <- function(name) file.path("/usr/bin", name)

run_apple_tool <- function(name, args) {
  processx::run(apple_tool(name), args, error_on_status = FALSE, stdin = NULL)
}

#' How a macOS build is signed
#'
#' The certificate comes from `APPLE_CERTIFICATE` or `CSC_LINK`, or else from
#' the user's keychain. `APPLE_SIGNING_IDENTITY`, or else
#' `signing.mac.identity`, says which identity to use. On a Mac and without a
#' certificate, the identity is looked up here ([choose_signing_identity()]).
#'
#' @param config List. The effective configuration.
#' @param call Environment. The call to name in the errors.
#' @return A list as [resolve_signing()] describes, with `certificate`,
#'   `wanted`, the identity asked for, and `identity`.
#' @keywords internal
resolve_mac_signing <- function(config, call = rlang::caller_env()) {
  mac <- config$signing$mac
  on_mac <- identical(detect_current_platform(), "mac")
  if (on_mac) {
    for (tool in c("codesign", "security")) {
      if (!file.exists(apple_tool(tool))) {
        abort_signing_tool(tool, "It is part of macOS, in {.path /usr/bin}.", call = call)
      }
    }
  }

  wanted <- env_value("APPLE_SIGNING_IDENTITY") %||%
    (if (is_nonempty_string(mac$identity)) mac$identity)
  if (identical(wanted, "-")) {
    cli::cli_abort(c(
      "{.val -} is not a signing identity.",
      "i" = "It stands for an ad-hoc signature, which an app gets without {.code sign = TRUE}."
    ), class = "shinytauri_signing_no_identity", call = call)
  }
  certificate <- signing_certificate(
    c(APPLE_CERTIFICATE = "APPLE_CERTIFICATE_PASSWORD", CSC_LINK = "CSC_KEY_PASSWORD"),
    call = call
  )

  notary <- notary_credentials(mac, call = call)
  if (on_mac && length(notary) > 0) {
    for (tool in c("notarytool", "stapler")) {
      if (run_apple_tool("xcrun", c("--find", tool))$status != 0) {
        abort_signing_tool(
          tool, "Install the Xcode Command Line Tools: {.code xcode-select --install}",
          call = call
        )
      }
    }
  }

  identity <- if (on_mac && is.null(certificate)) {
    choose_signing_identity(find_signing_identities(lasting_keychains()), wanted, call = call)
  }
  provider <- env_value("APPLE_PROVIDER_SHORT_NAME")
  list(env = c(notary, APPLE_PROVIDER_SHORT_NAME = provider),
       certificate = certificate, wanted = wanted, identity = identity)
}

#' The credentials for Apple's notary service
#'
#' Tauri notarizes a signed app whenever it finds complete credentials. They
#' are an Apple ID (`APPLE_ID`, `APPLE_PASSWORD` or
#' `APPLE_APP_SPECIFIC_PASSWORD`, and a team ID from `APPLE_TEAM_ID` or
#' `signing.mac.team_id`), or an App Store Connect API key. shinyelectron and
#' electron-builder give the key's path in `APPLE_API_KEY` and its ID in
#' `APPLE_API_KEY_ID`; Tauri reads the ID from `APPLE_API_KEY` and the path
#' from `APPLE_API_KEY_PATH`. Both ways work here.
#'
#' Tauri says only in its output that it skips an app with incomplete
#' credentials, so this warns. Without a team ID Tauri stops, after it has
#' compiled the app, so this stops.
#'
#' @param mac List. The `signing.mac` settings.
#' @param call Environment. The call to name in the error.
#' @return Named character vector of Tauri's variables, empty when the app is
#'   not notarized.
#' @keywords internal
notary_credentials <- function(mac, call = rlang::caller_env()) {
  id <- env_value("APPLE_ID")
  password <- env_value(c("APPLE_PASSWORD", "APPLE_APP_SPECIFIC_PASSWORD"))
  team <- env_value("APPLE_TEAM_ID") %||%
    (if (is_nonempty_string(mac$team_id)) mac$team_id)
  if (!is.null(id) && !is.null(password)) {
    if (is.null(team)) {
      cli::cli_abort(c(
        "Notarizing with an Apple ID needs a team ID.",
        "i" = "Set {.field signing.mac.team_id} or {.envvar APPLE_TEAM_ID}."
      ), class = "shinytauri_signing_team_id_missing", call = call)
    }
    return(c(APPLE_ID = id, APPLE_PASSWORD = password, APPLE_TEAM_ID = team))
  }

  key_vars <- c("APPLE_API_KEY", "APPLE_API_KEY_ID", "APPLE_API_KEY_PATH", "APPLE_API_ISSUER")
  missing <- if (any(nzchar(Sys.getenv(key_vars)))) {
    key <- env_value("APPLE_API_KEY")
    key_is_path <- !is.null(env_value("APPLE_API_KEY_ID")) || names_a_file(key)
    key_id <- env_value("APPLE_API_KEY_ID") %||% (if (!key_is_path) key)
    if (!is.null(key_id) && is_key_text(key_id)) key_id <- NULL
    path <- env_value("APPLE_API_KEY_PATH") %||%
      (if (key_is_path) key else find_api_key(key_id))
    issuer <- env_value("APPLE_API_ISSUER")
    if (!is.null(key_id) && !is.null(issuer) && names_a_file(path)) {
      return(c(APPLE_API_KEY = key_id, APPLE_API_ISSUER = issuer,
               APPLE_API_KEY_PATH = as.character(fs::path_abs(path.expand(path)))))
    }
    c("the ID of the API key in {.envvar APPLE_API_KEY_ID}"[is.null(key_id)],
      "the {.file .p8} file of the API key in {.envvar APPLE_API_KEY_PATH}"[!names_a_file(path)],
      "the issuer of the API key in {.envvar APPLE_API_ISSUER}"[is.null(issuer)])
  } else if (!is.null(id)) {
    "the app-specific password in {.envvar APPLE_APP_SPECIFIC_PASSWORD}"
  } else if (!is.null(password)) {
    "the Apple ID in {.envvar APPLE_ID}"
  }

  if (length(missing) > 0) {
    warn_signing(c(
      "The app will not be notarized: the credentials are not complete.",
      stats::setNames(paste("Missing:", missing), rep("x", length(missing)))
    ), class = "shinytauri_signing_notarize_incomplete")
  } else if (!is.null(env_value("APPLE_KEYCHAIN_PROFILE"))) {
    warn_signing(c(
      "The app will not be notarized: Tauri cannot use {.envvar APPLE_KEYCHAIN_PROFILE}.",
      "i" = notary_hint()
    ), class = "shinytauri_signing_keychain_profile")
  } else if (isTRUE(mac$notarize)) {
    warn_signing(c(
      "The app will not be notarized: {.field signing.mac.notarize} is on, but no credentials are set.",
      "i" = notary_hint()
    ), class = "shinytauri_signing_notarize_skipped")
  }
  character()
}

notary_hint <- function() {
  paste("Set {.envvar APPLE_ID}, {.envvar APPLE_APP_SPECIFIC_PASSWORD} and {.envvar APPLE_TEAM_ID},",
        "or {.envvar APPLE_API_KEY_ID}, {.envvar APPLE_API_KEY_PATH} and {.envvar APPLE_API_ISSUER}.")
}

# The key file of an API key in the folders where Apple's tools look for it.
find_api_key <- function(key_id) {
  folders <- c("~/private_keys", "~/.private_keys", "~/.appstoreconnect/private_keys")
  if (!is.null(key_id)) {
    Find(names_a_file, file.path(folders, paste0("AuthKey_", key_id, ".p8")))
  }
}

#' List the code signing identities in the keychains
#'
#' Reads certificates only, which never asks for permission.
#'
#' @param keychain Character vector of keychains, or `NULL` for those on the
#'   user's search list.
#' @return A data frame with `hash`, the SHA-1 hash of the certificate,
#'   `name`, and `valid`, which is `FALSE` for a certificate that this Mac
#'   does not trust or that has expired.
#' @keywords internal
find_signing_identities <- function(keychain = NULL) {
  out <- run_apple_tool("security", c("find-identity", "-p", "codesigning", keychain))$stdout
  lines <- strsplit(out, "\n", fixed = TRUE)[[1]]
  rows <- regmatches(lines, regexec("^ *[0-9]+\\) ([0-9A-F]{40}) \"(.*)\"", lines))
  # The valid ones are listed a second time, under a heading.
  second <- cumsum(grepl("Valid identities only", lines, fixed = TRUE)) > 0
  found <- lengths(rows) > 0
  hashes <- vapply(rows[found], `[[`, character(1), 2)
  first <- !duplicated(hashes)
  data.frame(
    hash = hashes[first],
    name = vapply(rows[found], `[[`, character(1), 3)[first],
    valid = hashes[first] %in% hashes[second[found]]
  )
}

#' Choose the identity that signs a macOS build
#'
#' @param found Data frame from [find_signing_identities()].
#' @param wanted Character. The whole name, a part of it, or the SHA-1 hash of
#'   an identity. `NULL` takes the one "Developer ID Application" identity:
#'   the kind that Gatekeeper accepts from outside the App Store.
#' @param var Character. The variable that gave the certificate that `found`
#'   comes from, or `NULL` for the user's keychains. A certificate file
#'   is taken as it is, whatever its name.
#' @param call Environment. The call to name in the errors.
#' @return `list(name, hash)`. Stops with class
#'   `shinytauri_signing_no_identity` when there is none or more than one,
#'   and with class `shinytauri_signing_identity_mismatch` when the
#'   certificate in `var` is not the one wanted.
#' @keywords internal
choose_signing_identity <- function(found, wanted = NULL, var = NULL,
                                    call = rlang::caller_env()) {
  if (is.null(wanted)) {
    developer <- startsWith(found$name, "Developer ID Application:")
    if (is.null(var)) {
      matches <- found[developer & found$valid, ]
    } else {
      matches <- utils::head(if (any(developer)) found[developer, ] else found, 1)
    }
  } else {
    exact <- found$name == wanted | found$hash == toupper(wanted)
    matches <- found[if (any(exact)) exact else grepl(wanted, found$name, fixed = TRUE), ]
    if (any(matches$valid)) matches <- matches[matches$valid, ]
  }
  if (nrow(matches) == 1) {
    return(list(name = matches$name, hash = matches$hash))
  }

  if (nrow(matches) > 1) {
    listed <- cli_escape(paste0(matches$name, " (", matches$hash, ")"))
    cli::cli_abort(c(
      "{nrow(matches)} identities in the keychain can sign this build.",
      stats::setNames(listed, rep("*", length(listed))),
      "i" = "Set {.field signing.mac.identity} to the name of one, or to its hash when they have the same name."
    ), class = "shinytauri_signing_no_identity", call = call)
  }
  if (!is.null(var)) {
    cli::cli_abort(c(
      "The certificate in {.envvar {var}} is not {.val {wanted}}.",
      "i" = "It is {.val {found$name}}.",
      "i" = "Change {.field signing.mac.identity}, or leave it out to use the certificate's own name."
    ), class = "shinytauri_signing_identity_mismatch", call = call)
  }
  cli::cli_abort(c(
    if (is.null(wanted)) {
      "Signing a macOS build needs a {.val Developer ID Application} certificate, and the keychain has none."
    } else {
      "The keychain has no code signing identity {.val {wanted}}."
    },
    "i" = "{.code security find-identity -p codesigning} lists the identities it has.",
    "i" = "Or set {.envvar CSC_LINK} or {.envvar APPLE_CERTIFICATE} to a {.file .p12} file, and {.envvar CSC_KEY_PASSWORD} or {.envvar APPLE_CERTIFICATE_PASSWORD} to its password."
  ), class = "shinytauri_signing_no_identity", call = call)
}

# --- The temporary keychain ---

#' Make a keychain that holds one certificate
#'
#' The keychain gets a random password and is put first on the user's search
#' list, where Tauri's codesign finds it, before a keychain that has the same
#' certificate but would ask for permission to use it. The login keychain is
#' not touched. [remove_signing_keychain()] undoes all of it, also when a
#' step here fails.
#'
#' @param path Character. The keychain's path, in a folder that only this user
#'   can read. Its file name must be unique.
#' @param certificate List from [signing_certificate()], with `path` set.
#' @param wanted Character. The identity asked for, or `NULL`.
#' @param call Environment. The call to name in the errors.
#' @return The identity, from [choose_signing_identity()]. Stops with class
#'   `shinytauri_signing_keychain_failed` when macOS refuses a step, and with
#'   class `shinytauri_signing_certificate_unreadable` when the certificate or
#'   its password is wrong.
#' @keywords internal
create_signing_keychain <- function(path, certificate, wanted = NULL,
                                    call = rlang::caller_env()) {
  source <- file("/dev/urandom", "rb", raw = TRUE)
  on.exit(close(source), add = TRUE)
  password <- paste(readBin(source, "raw", 24), collapse = "")

  secretly <- function(...) {
    result <- run_security_secretly(c(...))
    if (result$status != 0) abort_keychain(result, call = call)
  }
  secretly("create-keychain", "-p", password, path)
  secretly("unlock-keychain", "-p", password, path)
  # Without options, the keychain never locks itself, however long the build.
  secretly("set-keychain-settings", path)

  format <- if (is_pem(readBin(certificate$path, "raw", 11))) "pemseq" else "pkcs12"
  result <- run_security_secretly(c(
    "import", certificate$path, "-k", path, "-f", format, "-t", "agg",
    "-P", certificate$password, "-T", "/usr/bin/codesign"
  ))
  found <- if (result$status == 0) find_signing_identities(path)
  if (is.null(found) || nrow(found) == 0) {
    cli::cli_abort(c(
      "The certificate in {.envvar {certificate$var}} cannot sign the app.",
      if (is.null(found)) {
        local_r_output_bullets(mask_secrets(result$stderr), "macOS could not read it:")
      } else {
        c("x" = "It has no certificate for code signing that comes with its private key.")
      },
      "i" = "Export it from Keychain Access as a {.file .p12} file, and set {.envvar {certificate$password_var}} to the password you choose there."
    ), class = "shinytauri_signing_certificate_unreadable", call = call)
  }
  identity <- choose_signing_identity(found, wanted, var = certificate$var, call = call)

  # Without this, macOS asks for permission when codesign uses the key.
  secretly("set-key-partition-list", "-S", "apple-tool:,apple:,codesign:",
           "-s", "-k", password, path)

  listed <- keychain_search_list()
  if (is.null(listed)) {
    abort_keychain(list(stderr = "The keychain search list could not be read."), call = call)
  }
  result <- set_keychain_search_list(c(path, listed))
  if (result$status != 0) abort_keychain(result, call = call)
  identity
}

#' Delete a temporary keychain
#'
#' Takes it off the user's search list first. Other changes that were made to
#' the list meanwhile, as by another build, stay.
#'
#' @param path Character. The keychain's path.
#' @return `NULL`, invisibly. Warns with class
#'   `shinytauri_signing_keychain_left` when it is still there afterwards.
#' @keywords internal
remove_signing_keychain <- function(path) {
  # macOS can spell the path in another way, as with /private in front, so
  # compare its end: the folder has a unique name too.
  end <- function(paths) file.path(basename(dirname(paths)), basename(paths))
  is_this <- function(listed) end(listed %||% character()) == end(path)
  listed <- keychain_search_list()
  if (any(is_this(listed))) {
    set_keychain_search_list(listed[!is_this(listed)])
  }
  if (file.exists(path)) {
    run_apple_tool("security", c("delete-keychain", path))
  }
  if (file.exists(path) || any(is_this(keychain_search_list()))) {
    cli::cli_warn(c(
      "The temporary keychain {.path {path}} could not be removed.",
      "i" = "Remove it with {.code security delete-keychain \"{path}\"}."
    ), class = "shinytauri_signing_keychain_left")
  }
  invisible(NULL)
}

#' Remove the temporary keychains of builds that were killed
#'
#' Such a keychain stays unlocked and on the search list, so any program could
#' sign with its key. Its name has the number of the process that made it
#' (`is_signing_keychain()`). It is removed when that process has ended, or
#' when the number now belongs to a process that started later.
#'
#' @return `NULL`, invisibly. Warns as [remove_signing_keychain()] does.
#' @keywords internal
remove_leftover_keychains <- function() {
  listed <- keychain_search_list()
  for (path in listed[is_signing_keychain(listed)]) {
    # A build lists its keychain only while the file is there.
    made <- file.mtime(dirname(path))
    started <- if (!is.na(made)) process_start(signing_keychain_pid(path))
    # The clock may have been set back a little in between.
    if (is.null(started) || started > made + 60) {
      remove_signing_keychain(path)
      unlink(dirname(path), recursive = TRUE, expand = FALSE)
    }
  }
  invisible(NULL)
}

# Whether open_signing() made these keychains: `<name>/<name>.keychain-db`,
# where the name is `shinytauri-signing-<process number>-<random part>`.
is_signing_keychain <- function(paths) {
  paths <- paths %||% character()
  folder <- basename(dirname(paths))
  grepl("^shinytauri-signing-[0-9]{1,9}-[0-9a-f]+$", folder) &
    basename(paths) == paste0(folder, ".keychain-db")
}

signing_keychain_pid <- function(path) {
  as.integer(sub("^shinytauri-signing-([0-9]+)-.*", "\\1", basename(path)))
}

# The keychains that find_signing_identities() looks in: NULL, for all on the
# search list, or those without the temporary ones of other builds.
lasting_keychains <- function() {
  listed <- keychain_search_list(domain = NULL)
  temporary <- is_signing_keychain(listed)
  if (any(temporary)) listed[!temporary]
}

#' When a process started
#'
#' @param pid Integer. The number of the process.
#' @return The time, to the second, or `NULL` when this user has no such
#'   process. A time long ago when `ps` does not tell.
#' @keywords internal
process_start <- function(pid) {
  if (!isTRUE(tools::pskill(pid, 0))) {
    return(NULL)
  }
  shown <- run_command_safe("/bin/ps", c("-o", "etime=", "-p", pid))$stdout
  elapsed <- elapsed_seconds(shown)
  if (is.na(elapsed)) .POSIXct(0) else Sys.time() - elapsed
}

# The seconds in what `ps` shows as `[[days-]hours:]minutes:seconds`.
elapsed_seconds <- function(shown) {
  vapply(strsplit(trimws(shown), "[-:]"), function(parts) {
    parts <- rev(suppressWarnings(as.numeric(parts)))
    if (length(parts) %in% 2:4) sum(parts * c(1, 60, 3600, 86400)[seq_along(parts)]) else NA_real_
  }, numeric(1))
}

# The keychains on the user's search list, or NULL when it cannot be read.
# Without a domain, the list has the system's keychain too.
keychain_search_list <- function(domain = "user") {
  result <- run_apple_tool("security", c("list-keychains", if (!is.null(domain)) c("-d", domain)))
  if (result$status == 0) {
    lines <- gsub("^\\s*\"|\"\\s*$", "", strsplit(result$stdout, "\n", fixed = TRUE)[[1]])
    lines[nzchar(trimws(lines))]
  }
}

set_keychain_search_list <- function(paths) {
  run_apple_tool("security", c("list-keychains", "-d", "user", "-s", paths))
}

#' Run one `security` command without showing its arguments
#'
#' Any process can read the arguments of another, and these hold passwords.
#' `security -i` reads its commands from standard input instead.
#'
#' @param args Character vector. The command and its arguments.
#' @return `list(status, stderr)`.
#' @keywords internal
run_security_secretly <- function(args) {
  quoted <- paste0("\"", gsub("([\\\\\"])", "\\\\\\1", args), "\"")
  line <- paste(c(args[[1]], quoted[-1]), collapse = " ")
  process <- processx::process$new(apple_tool("security"), "-i",
                                   stdin = "|", stdout = NULL, stderr = "|")
  process$write_input(paste0(line, "\n"))
  close(process$get_input_connection())
  process$wait(60000)
  if (process$is_alive()) {
    process$kill()
    return(list(status = 1L, stderr = "security did not answer within a minute."))
  }
  list(status = process$get_exit_status(), stderr = process$read_all_error())
}

abort_keychain <- function(result, call = rlang::caller_env()) {
  cli::cli_abort(c(
    "Could not make a temporary keychain for the signing certificate.",
    local_r_output_bullets(mask_secrets(result$stderr), "macOS reports:")
  ), class = "shinytauri_signing_keychain_failed", call = call)
}

# --- The programs and libraries of the runtime ---

#' The type of a Mach-O file
#'
#' Reads the start of the file. A universal file holds one Mach-O file for
#' each architecture, and has the type of the first.
#'
#' @param path Character. Path to a file.
#' @return Integer. Apple's number for the type, such as 2 for a program and
#'   6 for a library, or `NA` for any other file. A Java class file starts
#'   with the same four bytes as a universal file, but then has its version,
#'   45 or more, where the other counts its architectures.
#' @keywords internal
macho_type <- function(path) {
  source <- file(path, "rb")
  on.exit(close(source))
  magic <- function(header) paste(utils::head(header, 4), collapse = "")
  number <- function(bytes, endian) readBin(bytes, "integer", endian = endian)

  header <- readBin(source, "raw", 24)
  if (magic(header) %in% c("cafebabe", "cafebabf") && length(header) == 24) {
    if (!number(header[5:8], "big") %in% 1:20) {
      return(NA_integer_)
    }
    # The offset has 32 bits, or 64 in the second form.
    offset <- if (magic(header) == "cafebabe") header[17:20] else header[21:24]
    seek(source, number(offset, "big"))
    header <- readBin(source, "raw", 24)
  }
  endian <- switch(magic(header),
    cffaedfe = , cefaedfe = "little",
    feedfacf = , feedface = "big"
  )
  if (is.null(endian) || length(header) < 16) {
    return(NA_integer_)
  }
  number(header[13:16], endian)
}

#' Find the Mach-O files in a folder
#'
#' Links are left out, since the file that each one points to is found too.
#' So are object files, which macOS never loads.
#'
#' @param dir Character. The folder, searched with its subfolders.
#' @return Data frame with `path`, `depth`, the number of folders above, and
#'   `program`, which is `FALSE` for a library. The deepest come first, and at
#'   each depth the libraries.
#' @keywords internal
find_macho_files <- function(dir) {
  files <- as.character(fs::dir_ls(dir, all = TRUE, recurse = TRUE, type = "file"))
  types <- vapply(files, macho_type, integer(1), USE.NAMES = FALSE)
  found <- data.frame(path = files, depth = lengths(strsplit(files, "/", fixed = TRUE)),
                      program = types %in% 2L)
  object <- 1L
  found <- found[!is.na(types) & types != object, ]
  found[order(-found$depth, found$program), ]
}

#' Sign the Mach-O files in a folder
#'
#' Apple's notary service refuses an app with any program or library that is
#' not signed with a Developer ID, the hardened runtime and a timestamp.
#' Tauri signs none under `Contents/Resources`, and `codesign --verify --deep`
#' on the app does not look at them. So each file is signed here, where it is,
#' and then checked by itself.
#'
#' The signature of a framework or an app covers the files inside it, so those
#' are signed first.
#'
#' A program keeps the entitlements it has and gets those of
#' `RUNTIME_ENTITLEMENTS`. A library has none: macOS reads only the program's.
#'
#' The debug symbols (`.dSYM` folders) that some R packages come with are
#' deleted. Their signature is kept beside the file, where Tauri removes it,
#' so they would be in the app unsigned. Only a debugger reads them.
#'
#' @param dir Character. The project's `resources` folder. It holds copies, so
#'   the cached runtime is not changed.
#' @param signing List from [open_signing()].
#' @param verbose Logical. Whether to say how many files are signed.
#' @return The paths of the signed files, invisibly. Stops with class
#'   `shinytauri_signing_failed` when one cannot be signed.
#' @keywords internal
sign_macos_files <- function(dir, signing, verbose = TRUE) {
  symbols <- fs::dir_ls(dir, all = TRUE, recurse = TRUE, type = "directory",
                        regexp = "[.]dSYM$")
  unlink(symbols, recursive = TRUE, expand = FALSE)
  found <- find_macho_files(dir)
  files <- found$path
  if (length(files) == 0) {
    return(invisible(files))
  }
  if (verbose) {
    cli::cli_alert_info("Signing {length(files)} program{?s} and librar{?y/ies} in {.path {dir}}...")
  }

  args <- c("--force", "--sign", signing$identity$hash,
            if (!is.null(signing$keychain)) c("--keychain", signing$keychain),
            "--options", "runtime", "--timestamp")
  plist <- tempfile("entitlements-", fileext = ".plist")
  on.exit(unlink(plist, expand = FALSE), add = TRUE)
  for (level in split(found, -found$depth)) {
    for (batch in batches(level$path[!level$program])) {
      run_codesign(c(args, batch))
    }
    for (program in level$path[level$program]) {
      # An unsigned program has no entitlements to print, and codesign fails.
      own <- run_apple_tool("codesign", c("-d", "--entitlements", "-", "--xml", program))
      writeLines(merge_entitlements(if (own$status == 0) own$stdout), plist)
      run_codesign(c(args, "--entitlements", plist, program))
    }
  }

  for (batch in batches(files)) {
    check_macos_signatures(batch, signing$identity)
  }
  invisible(files)
}

# codesign takes many files at once, but a command line has a limit.
batches <- function(files, size = 50) {
  split(files, (seq_along(files) - 1) %/% size)
}

#' Add the runtime's entitlements to a program's own
#'
#' `get-task-allow`, which lets a debugger attach, is taken out, since the
#' notary service refuses it.
#'
#' @param own Character. The property list that `codesign -d --entitlements`
#'   prints, possibly empty, or `NULL`.
#' @return Character. A property list with both. An entitlement that the
#'   program has keeps its value.
#' @keywords internal
merge_entitlements <- function(own = NULL) {
  own <- paste(own, collapse = "\n")
  own <- if (grepl("<dict>.*</dict>", own)) {
    sub("(?s)^.*?<dict>(.*)</dict>.*$", "\\1", own, perl = TRUE)
  } else {
    ""
  }
  own <- gsub("<key>com\\.apple\\.security\\.get-task-allow</key>\\s*<(true|false)/>", "", own)
  keys <- paste0("<key>", RUNTIME_ENTITLEMENTS, "</key>")
  missing <- !vapply(keys, grepl, logical(1), x = own, fixed = TRUE)
  paste0(
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
    "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ",
    "\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
    "<plist version=\"1.0\"><dict>", own,
    paste(c(keys[missing], ""), collapse = "<true/>"),
    "</dict></plist>"
  )
}

#' Run codesign
#'
#' Each signature needs an answer from Apple's timestamp server, and a runtime
#' has over a hundred, so a failure there is tried again.
#'
#' @param args Character vector. The arguments.
#' @param waits Numeric vector. The seconds to wait before each new try.
#' @param call Environment. The call to name in the error.
#' @return `NULL`, invisibly. Stops with class `shinytauri_signing_failed`.
#' @keywords internal
run_codesign <- function(args, waits = c(2, 10), call = rlang::caller_env()) {
  result <- run_apple_tool("codesign", args)
  for (wait in waits) {
    if (result$status == 0 || !grepl("timestamp", result$stderr, fixed = TRUE)) break
    Sys.sleep(wait)
    result <- run_apple_tool("codesign", args)
  }
  if (result$status != 0) {
    abort_codesign("{.code codesign} could not sign the app's files.",
                   local_r_output_bullets(mask_secrets(result$stderr), "It reports:"),
                   call = call)
  }
  invisible(NULL)
}

abort_codesign <- function(message, details, call = rlang::caller_env(),
                           .envir = parent.frame()) {
  cli::cli_abort(c(message, details), class = "shinytauri_signing_failed",
                 call = call, .envir = .envir)
}

#' Check the signature of each file
#'
#' @param files Character vector of paths.
#' @param identity List. The identity that [choose_signing_identity()] gave.
#' @param call Environment. The call to name in the error.
#' @return `TRUE`, invisibly. Stops with class `shinytauri_signing_failed` when
#'   a file is not signed with `identity`, the hardened runtime and a
#'   timestamp.
#' @keywords internal
check_macos_signatures <- function(files, identity, call = rlang::caller_env()) {
  result <- run_apple_tool("codesign", c("--verify", "--strict", files))
  if (result$status != 0) {
    abort_codesign("A signature in the app is not valid.",
                   local_r_output_bullets(result$stderr, "{.code codesign} reports:"),
                   call = call)
  }

  # codesign describes the files in the order they are given.
  lines <- strsplit(run_apple_tool("codesign", c("-d", "-vv", files))$stderr,
                    "\n", fixed = TRUE)[[1]]
  file <- cumsum(startsWith(lines, "Executable="))
  said_of_each <- function(pattern) seq_along(files) %in% file[grepl(pattern, lines)]
  # The first authority is the certificate that signed. Those after it issued
  # the one before.
  authority <- startsWith(lines, "Authority=")
  signer <- authority & !duplicated(ifelse(authority, file, -seq_along(file)))
  by_identity <- seq_along(files) %in%
    file[signer & lines == paste0("Authority=", identity$name)]

  bad <- files[!(by_identity & said_of_each("^CodeDirectory .*flags=.*\\(.*runtime") &
                   said_of_each("^Timestamp="))]
  if (length(bad) > 0) {
    shown <- cli_escape(utils::head(bad, 5))
    abort_codesign(
      "{length(bad)} file{?s} {?is/are} not signed with {.val {identity$name}}, the hardened runtime and a timestamp.",
      stats::setNames(shown, rep("*", length(shown))), call = call
    )
  }
  invisible(TRUE)
}

#' Check the signature of a built app
#'
#' This is the check that Apple makes of the app as a whole. It does not look
#' at the programs under `Contents/Resources`, which [sign_macos_files()]
#' has checked.
#'
#' @param app Character. Path to the `.app`.
#' @param identity List. The identity that signed it.
#' @return `TRUE`, invisibly. Stops with class `shinytauri_signing_failed`.
#' @keywords internal
check_macos_app <- function(app, identity) {
  result <- run_apple_tool("codesign", c("--verify", "--deep", "--strict", app))
  if (result$status != 0) {
    abort_codesign("The signature of {.path {app}} is not valid.",
                   local_r_output_bullets(result$stderr, "{.code codesign} reports:"))
  }
  details <- run_apple_tool("codesign", c("-d", "-vv", app))$stderr
  if (!grepl(paste0("\nAuthority=", identity$name, "\n"), details, fixed = TRUE)) {
    abort_codesign("{.path {app}} is not signed with {.val {identity$name}}.", NULL)
  }
  invisible(TRUE)
}
