# What a build with updates makes besides the installers: the update files,
# their signatures, and latest.json, the feed in which an installed app looks
# for a newer version.

# The ending of each bundle's update file. On macOS that is an archive of the
# app; on Windows and Linux it is the installer itself. An installed app takes
# the file of the kind it was installed from, and otherwise the first of these
# that its system has.
UPDATE_ENDINGS <- c(
  app = ".app.tar.gz",
  nsis = "-setup.exe",
  msi = ".msi",
  appimage = ".AppImage",
  deb = ".deb",
  rpm = ".rpm"
)

#' Where an app finds its updates
#'
#' @param config List. The configuration, with updates on.
#' @param version Character. The version being built.
#' @return A list of two addresses. `feed` is that of `latest.json`: on GitHub
#'   the one in the latest release, which is never a prerelease. `files` is that
#'   of the folder with this version's update files: on GitHub the release with
#'   the tag `v<version>`.
#' @keywords internal
update_addresses <- function(config, version) {
  updates <- config$updates
  if (identical(updates$provider, "generic")) {
    folder <- paste0(sub("/+$", "", updates$generic$url), "/")
    return(list(feed = paste0(folder, "latest.json"), files = folder))
  }
  releases <- sprintf("https://github.com/%s/%s/releases/",
                      updates$github$owner, updates$github$repo)
  tag <- utils::URLencode(paste0("v", version), reserved = TRUE)
  list(feed = paste0(releases, "latest/download/latest.json"),
       files = paste0(releases, "download/", tag, "/"))
}

#' The updater's settings in tauri.conf.json
#'
#' @param config List. The effective configuration, with the public key's text
#'   in `updates.pubkey`.
#' @param version Character. The version being built.
#' @return The `plugins.updater` settings, or `NULL` when updates are off. A
#'   feed over `http://`, which the updater otherwise refuses, sets
#'   `dangerousInsecureTransportProtocol`; [check_generic_update_url()] has
#'   warned about it.
#' @keywords internal
updater_conf <- function(config, version) {
  if (!isTRUE(config$updates$enabled)) {
    return(NULL)
  }
  feed <- update_addresses(config, version)$feed
  conf <- list(pubkey = config$updates$pubkey, endpoints = I(feed))
  if (grepl("^http://", feed, ignore.case = TRUE)) {
    conf$dangerousInsecureTransportProtocol <- TRUE
  }
  conf
}

# The updater's name for a Rust target, such as "darwin-aarch64".
update_target <- function(triple) {
  os <- Find(function(os) grepl(os, triple, fixed = TRUE), c("darwin", "windows", "linux"))
  paste(os, sub("-.*$", "", triple), sep = "-")
}

#' The names of a build's update files
#'
#' Tauri names a file after the app, and GitHub replaces spaces and other
#' characters in the names of uploaded files, so the address in the feed would
#' not fit. The macOS archive has no architecture in its name either, so the
#' files of two Macs would be the same. These names have neither problem.
#'
#' @param app_slug Character. The app's slug.
#' @param version Character. The version being built.
#' @param triple Character. The Rust target.
#' @param bundles Character vector. The bundles, from [build_bundles()].
#' @return Character vector, such as
#'   `"my-app_1.2.0_darwin-aarch64.app.tar.gz"`, named by bundle. A bundle that
#'   cannot update an app, the disk image, has no name here.
#' @keywords internal
update_file_names <- function(app_slug, version, triple, bundles) {
  kinds <- intersect(names(UPDATE_ENDINGS), bundles)
  stats::setNames(
    paste0(app_slug, "_", version, "_", update_target(triple), UPDATE_ENDINGS[kinds]),
    kinds
  )
}

#' Copy an update file and its signature
#'
#' @param folder Character. The bundle's folder in cargo's output.
#' @param kind Character. The bundle.
#' @param to Character. The path of the copy. The signature goes beside it,
#'   with `.sig` added to the name.
#' @return `to`. Stops with class `shinytauri_update_file_missing` when Tauri
#'   wrote no update file or no signature.
#' @keywords internal
copy_update_file <- function(folder, kind, to) {
  pattern <- if (kind == "app") "\\.app\\.tar\\.gz$" else bundle_pattern(kind)
  from <- list.files(folder, pattern = pattern, full.names = TRUE)
  from <- from[file.exists(paste0(from, ".sig"))]
  if (length(from) != 1) {
    cli::cli_abort(c(
      "The build left no signed update file for the {.val {kind}} bundle.",
      "i" = "The Tauri CLI output, shown with {.code verbose = TRUE}, names the files it wrote and any it could not sign."
    ), class = "shinytauri_update_file_missing")
  }
  fs::file_copy(paste0(from, c("", ".sig")), paste0(to, c("", ".sig")), overwrite = TRUE)
  as.character(to)
}

#' The entries of the feed for one target
#'
#' @param dir Character. The folder that holds the update files and their
#'   signatures.
#' @param triple Character. The Rust target.
#' @param files Character vector from [update_file_names()].
#' @param address Character. The address of the folder the files will be in,
#'   from [update_addresses()].
#' @return A list of entries, each with `signature`, the content of the
#'   signature file, and `url`. Each file is there for the apps installed from
#'   that kind of bundle, such as `windows-x86_64-msi`. The first one also
#'   stands for the target itself, for an app that does not know its kind.
#' @keywords internal
update_platforms <- function(dir, triple, files, address) {
  entries <- lapply(files, function(file) {
    list(signature = read_key_file(fs::path(dir, paste0(file, ".sig"))),
         url = paste0(address, utils::URLencode(file, reserved = TRUE)))
  })
  target <- update_target(triple)
  names(entries) <- paste(target, names(files), sep = "-")
  c(entries, stats::setNames(entries[1], target))
}

#' Write the feed of an update
#'
#' @param path Character. The file to write.
#' @param version Character. The version that the feed offers.
#' @param platforms List from [update_platforms()].
#' @param pub_date Character or `NULL`. When it was published, as RFC 3339. The
#'   updater refuses a feed with any other text here.
#' @param notes Character or `NULL`. What is new.
#' @return `path`, invisibly.
#' @keywords internal
write_latest_json <- function(path, version, platforms,
                              pub_date = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
                              notes = NULL) {
  feed <- list(version = version, notes = notes, pub_date = pub_date, platforms = platforms)
  jsonlite::write_json(Filter(Negate(is.null), feed), path, auto_unbox = TRUE, pretty = TRUE)
  invisible(path)
}

# Say where the files in `dist` go.
alert_update_files <- function(config, version, dist) {
  if (identical(config$updates$provider, "generic")) {
    cli::cli_alert_info("To publish the update, upload the files in {.path {dist}} to {.url {update_addresses(config, version)$files}}")
  } else {
    cli::cli_alert_info("To publish the update, create the GitHub release {.val {paste0('v', version)}} with the files in {.path {dist}}")
  }
  cli::cli_alert_info("A build on each system writes its own {.file latest.json}. Join them with {.fn merge_latest_json} first.")
}

#' Join the update feeds of several builds
#'
#' A build writes `latest.json` for the system it ran on. An update for several
#' systems needs one file that has them all, since the installed apps read only
#' one. Build the same version on each system, then join the files before you
#' publish them.
#'
#' @param files Character vector. The paths of the `latest.json` files.
#' @param path Character string. The file to write, in a folder that exists. An
#'   existing file is replaced. Default `"latest.json"` in the working
#'   directory.
#'
#' @return `path`, invisibly. Stops with class
#'   `shinytauri_update_feed_unreadable` when a file is not an update feed, with
#'   class `shinytauri_update_feed_conflict` when the files are for different
#'   versions, or when two of them have different update files for the same
#'   system, and with class `shinytauri_update_feed_not_written` when `path`
#'   cannot be written.
#'
#' @examples
#' # The feeds of a macOS build and a Windows build, shortened
#' mac <- tempfile(fileext = ".json")
#' writeLines('{"version": "1.2.0", "platforms": {"darwin-aarch64":
#'   {"signature": "abc", "url": "https://example.com/my-app.app.tar.gz"}}}', mac)
#' win <- tempfile(fileext = ".json")
#' writeLines('{"version": "1.2.0", "platforms": {"windows-x86_64":
#'   {"signature": "def", "url": "https://example.com/my-app-setup.exe"}}}', win)
#'
#' feed <- merge_latest_json(c(mac, win), file.path(tempdir(), "latest.json"))
#' names(jsonlite::read_json(feed)$platforms)
#'
#' unlink(c(mac, win, feed))
#'
#' @seealso [enable_auto_updates()]
#' @export
merge_latest_json <- function(files, path = "latest.json") {
  if (!is.character(files) || length(files) == 0 || anyNA(files)) {
    cli::cli_abort("{.arg files} must hold the path of at least one {.file latest.json}.",
                   class = "shinytauri_update_feed_unreadable")
  }
  if (!is_nonempty_string(path)) {
    cli::cli_abort("{.arg path} must be the file to write.",
                   class = "shinytauri_update_feed_not_written")
  }
  if (!dir.exists(dirname(path.expand(path)))) {
    cli::cli_abort(c(
      "The folder of {.arg path}, {.path {dirname(path)}}, does not exist.",
      "i" = "Create it first, or choose another {.arg path}."
    ), class = "shinytauri_update_feed_not_written")
  }
  feeds <- lapply(files, read_latest_json, call = rlang::current_env())
  versions <- unique(vapply(feeds, `[[`, character(1), "version"))
  if (length(versions) > 1) {
    cli::cli_abort(c(
      "The update feeds are for different versions: {.val {versions}}.",
      "i" = "Build the same version on each system, then join the feeds."
    ), class = "shinytauri_update_feed_conflict")
  }

  platforms <- list()
  for (feed in feeds) {
    for (target in names(feed$platforms)) {
      entry <- feed$platforms[[target]]
      if (!identical(platforms[[target]] %||% entry, entry)) {
        cli::cli_abort(c(
          "Two of the update feeds have different files for {.val {target}}.",
          "i" = "Leave one of them out."
        ), class = "shinytauri_update_feed_conflict")
      }
      platforms[[target]] <- entry
    }
  }
  # The latest date, as each feed has the time of its own build.
  dates <- unlist(lapply(feeds, `[[`, "pub_date"))
  call <- rlang::current_env()
  tryCatch(
    suppressWarnings(write_latest_json(
      path, versions, platforms,
      pub_date = if (length(dates) > 0) max(dates),
      notes = unlist(lapply(feeds, `[[`, "notes"))[1]
    )),
    error = function(e) {
      cli::cli_abort("Could not write {.file {path}}.", parent = e,
                     class = "shinytauri_update_feed_not_written", call = call)
    }
  )
}

# The content of a feed, with an address and a signature for each target.
read_latest_json <- function(file, call = rlang::caller_env()) {
  feed <- if (file.exists(file)) {
    tryCatch(jsonlite::read_json(file), error = function(e) NULL)
  }
  entries <- if (is.list(feed)) feed$platforms
  whole <- is_named_list(entries) && length(entries) > 0 && is_nonempty_string(feed$version) &&
    all(vapply(entries, function(entry) {
      is.list(entry) && is_nonempty_string(entry$url) && is_nonempty_string(entry$signature)
    }, logical(1)))
  if (!whole) {
    cli::cli_abort(c(
      "{.file {file}} is not an update feed.",
      "i" = "{.fn export} writes one to {.file latest.json} in the {.path dist} folder when updates are on."
    ), class = "shinytauri_update_feed_unreadable", call = call)
  }
  feed
}
