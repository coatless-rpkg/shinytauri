# Helpers for update.R: what it serves, and how it reads the app's log.

UPDATE_INSTALLERS <- list(mac = "app", linux = "appimage",
                          win = c("nsis", "msi"))

# The options of update.R.
update_args <- function(args, os) {
  opts <- script_args(args, list(
    strategy = "system", installers = UPDATE_INSTALLERS[[os]][[1]],
    sign = FALSE, builds = "", out = file.path("smoke-out", "update"),
    timeout = 300
  ))
  opts$installers <- strsplit(opts$installers, ",", fixed = TRUE)[[1]]
  unknown <- setdiff(opts$installers, UPDATE_INSTALLERS[[os]])
  if (length(opts$installers) == 0L || length(unknown) > 0L) {
    stop("--installers must be among ",
         paste(UPDATE_INSTALLERS[[os]], collapse = ", "), " here", call. = FALSE)
  }
  if (opts$sign && os == "mac") {
    stop("--sign is not for macOS: nothing can press the buttons of a signed app",
         call. = FALSE)
  }
  opts
}

# The md5 sums of the files in `path`, a folder or one file, by name.
file_sums <- function(path) {
  if (!dir.exists(path)) return(unname(tools::md5sum(path)))
  names <- sort(list.files(path, recursive = TRUE, all.files = TRUE))
  stats::setNames(unname(tools::md5sum(file.path(path, names))), names)
}

# Changes one byte in the middle of `file`, which keeps its size.
change_byte <- function(file) {
  bytes <- readBin(file, "raw", file.size(file))
  middle <- length(bytes) %/% 2L + 1L
  bytes[[middle]] <- xor(bytes[[middle]], as.raw(1))
  writeBin(bytes, file)
}

# The project's update file for an app that `installer` installed.
update_file <- function(project, installer) {
  dist <- file.path(project, "dist")
  platforms <- jsonlite::read_json(file.path(dist, "latest.json"))$platforms
  entry <- platforms[endsWith(names(platforms), paste0("-", installer))]
  if (length(entry) != 1L) stop("latest.json has no ", installer, call. = FALSE)
  file.path(dist, basename(entry[[1]]$url))
}

# Puts the project's latest.json and the update file for `installer` into the
# folder `feed` as they are. Returns the file's name.
serve_update <- function(project, feed, installer) {
  unlink(list.files(feed, full.names = TRUE))
  file <- update_file(project, installer)
  copied <- file.copy(c(file.path(project, "dist", "latest.json"), file), feed)
  if (!all(copied)) stop("Could not copy the update to ", feed, call. = FALSE)
  basename(file)
}

# Changes the served latest.json: its version, or the signature of one file.
edit_feed <- function(feed, version = NULL, file = NULL, signature = NULL) {
  path <- file.path(feed, "latest.json")
  listed <- jsonlite::read_json(path)
  if (!is.null(version)) listed$version <- version
  if (!is.null(file)) {
    listed$platforms <- lapply(listed$platforms, function(entry) {
      if (basename(entry$url) == file) entry$signature <- signature
      entry
    })
  }
  jsonlite::write_json(listed, path, auto_unbox = TRUE, pretty = TRUE)
}

# Presses `key` in the window whose title `title()` gives, through `press`
# (smoke_real_key()). An app can change its title at any time, so the title is
# read again before each short search. Returns the last answer of `press`.
press_in_titled <- function(title, key, limit, press = smoke_real_key) {
  end <- Sys.time() + limit
  repeat {
    now <- title()
    sent <- if (length(now) == 1L) {
      press(now, key, wait = 5)
    } else {
      list(lines = character(), error = "the app logged no title")
    }
    if (is.null(sent$error) || Sys.time() > end) return(sent)
    Sys.sleep(0.5)
  }
}
