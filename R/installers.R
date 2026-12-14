# What the installers need beyond the app itself: the license page, the
# limits of an msi, and the settings that only some installers follow.

#' Project path of the license the Windows installers show
#'
#' A plain-text license for the NSIS installer alone stays text. Any other
#' is RTF: a license that already is, and every license of a build with an
#' msi, which shows nothing else.
#'
#' Tauri's msi step uses a license as it is only when the file's whole name
#' is `.rtf` (tauri-bundler 2.11.0 asks `Path::ends_with(".rtf")`, which
#' compares whole path parts). It would paste a file such as `license.rtf`
#' into another RTF file. So the copy has that name, in a folder of its own.
#'
#' @param license_file Character. Path to the license file, or `NULL`.
#' @param bundles Character vector. The bundles, from [build_bundles()].
#' @return Character. The path relative to the project, or `NULL` when there
#'   is no license or no Windows installer to show it.
#' @keywords internal
installer_license_path <- function(license_file, bundles) {
  if (is.null(license_file) || !any(c("nsis", "msi") %in% bundles)) {
    return(NULL)
  }
  if ("msi" %in% bundles || is_rtf_file(license_file)) {
    "build/installer-license/.rtf"
  } else {
    "build/installer-license/license.txt"
  }
}

#' Whether a license file is RTF, by its extension
#'
#' @param path Character. Path to the license file.
#' @return Logical.
#' @keywords internal
is_rtf_file <- function(path) {
  identical(tolower(tools::file_ext(path)), "rtf")
}

#' Copy the Windows installers' license into the build
#'
#' The file named by `installer.license_file` is copied to
#' [installer_license_path()], which `tauri.conf.json` names. [export()] has
#' already resolved the path against the app directory; a config passed
#' directly to [build_tauri_app()] uses paths relative to the working
#' directory.
#'
#' An RTF license is copied as it is. The copy of any other is UTF-8 without
#' a byte order mark: Tauri's NSIS step puts a UTF-8 mark in front of every
#' license, whatever its encoding. For an msi the text becomes RTF
#' ([license_rtf()]), since Tauri would paste it into an RTF file without
#' escaping it.
#'
#' @param output_dir Character. The Tauri project directory.
#' @param config List. The effective configuration.
#' @param bundles Character vector. The bundles, from [build_bundles()].
#' @return Invisibly, the path of the copy, or `NULL` when no license is set
#'   or no Windows installer is built. Stops with class
#'   `shinytauri_license_not_found` when the file does not exist.
#' @keywords internal
copy_installer_license <- function(output_dir, config, bundles) {
  license_file <- config$installer$license_file
  if (is.null(license_file)) {
    return(invisible(NULL))
  }
  if (!fs::is_file(license_file)) {
    cli::cli_abort(c(
      "License file not found: {.path {license_file}}",
      "i" = "In {.file _shinytauri.yml}, {.field installer.license_file} is relative to the app directory",
      "i" = "In a {.arg config} passed to {.fn build_tauri_app}, it must be absolute or relative to the working directory"
    ), class = "shinytauri_license_not_found")
  }
  path <- installer_license_path(license_file, bundles)
  if (is.null(path)) {
    return(invisible(NULL))
  }
  dest <- fs::path(output_dir, path)
  fs::dir_create(fs::path_dir(dest))
  if (is_rtf_file(license_file)) {
    fs::file_copy(license_file, dest, overwrite = TRUE)
  } else {
    text <- read_license_text(license_file)
    writeBin(charToRaw(if ("msi" %in% bundles) license_rtf(text) else text), dest)
  }
  invisible(dest)
}

#' Read a plain-text license
#'
#' @param path Character. Path to the text file: UTF-8, UTF-16 with a byte
#'   order mark, or Windows code page 1252, which covers Latin-1.
#' @return Character string in UTF-8, without a byte order mark.
#' @keywords internal
read_license_text <- function(path) {
  bytes <- readBin(path, "raw", n = file.size(path))
  starts_with <- function(mark) identical(utils::head(bytes, length(mark)), as.raw(mark))
  utf16 <- if (starts_with(c(0xff, 0xfe))) {
    "UTF-16LE"
  } else if (starts_with(c(0xfe, 0xff))) {
    "UTF-16BE"
  }
  if (!is.null(utf16)) {
    return(iconv(list(bytes[-(1:2)]), utf16, "UTF-8", sub = "?"))
  }
  if (starts_with(c(0xef, 0xbb, 0xbf))) {
    bytes <- bytes[-(1:3)]
  }
  # rawToChar() cannot hold a NUL byte, which no text has.
  text <- rawToChar(bytes[bytes != as.raw(0)])
  if (validUTF8(text)) {
    Encoding(text) <- "UTF-8"
    text
  } else {
    iconv(text, "CP1252", "UTF-8", sub = "?")
  }
}

#' Write a plain-text license as RTF
#'
#' The font is the one Tauri gives a license. Every character outside ASCII
#' is escaped, so the RTF reads the same in any code page.
#'
#' @param text Character string in UTF-8.
#' @return Character string. An RTF document in ASCII, with one paragraph for
#'   each line of `text`.
#' @keywords internal
license_rtf <- function(text) {
  points <- utf8ToInt(gsub("\r\n?", "\n", sub("\\s+$", "", text)))
  rtf <- intToUtf8(points, multiple = TRUE)
  special <- rtf %in% c("\\", "{", "}")
  rtf[special] <- paste0("\\", rtf[special])
  rtf[points < 32] <- ""
  rtf[points == 9] <- "\\tab "
  rtf[points == 10] <- "\\par "

  # \u takes a signed 16-bit number and then the character to show where
  # Unicode is not supported. A character above U+FFFF is two of them.
  escape <- function(unit) {
    sprintf("\\u%d?", as.integer(ifelse(unit > 32767, unit - 65536, unit)))
  }
  wide <- points > 126 & points <= 0xffff
  rtf[wide] <- escape(points[wide])
  pair <- points > 0xffff
  offset <- points[pair] - 0x10000
  rtf[pair] <- paste0(escape(0xd800 + offset %/% 0x400), escape(0xdc00 + offset %% 0x400))

  paste0(
    "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1{\\fonttbl{\\f0\\fnil\\fcharset0 Calibri;}}",
    "\\pard\\f0\\fs22 ", paste(rtf, collapse = ""), "\\par}"
  )
}

#' Stop when an msi cannot hold the app's version or text
#'
#' Windows Installer takes three numbers, at most 255, 255 and 65535, and a
#' fourth of at most 65535, which Tauri takes from the version's build or
#' else its prerelease. Tauri's msi holds its text in Windows code page 1252,
#' and Tauri writes that text into an XML file as it is, so `&`, `<` and `"`
#' would break the file. Tauri finds none of this before cargo has built the
#' whole app, so this runs before anything is written. The description is not
#' checked, since no msi holds it.
#'
#' @param bundles Character vector. The bundles, from [build_bundles()].
#' @param app_name Character string. The display name. The product name made
#'   from it ([tauri_product_name()]) has the same letters.
#' @param config List. The effective configuration.
#' @return `TRUE`, invisibly, also when `bundles` has no msi. Stops with class
#'   `shinytauri_msi_version` or `shinytauri_msi_text`.
#' @keywords internal
check_msi_limits <- function(bundles, app_name, config) {
  if (!"msi" %in% bundles) {
    return(invisible(TRUE))
  }
  version <- tauri_app_version(config$app$version %||% SHINYTAURI_DEFAULTS$app_version)
  parts <- regmatches(version, regexec(
    "^([0-9]+)\\.([0-9]+)\\.([0-9]+)(-([^+]+))?(\\+(.+))?$", version
  ))[[1]]
  fourth <- if (nzchar(parts[8])) parts[8] else parts[6]
  if (any(as.numeric(parts[2:4]) > c(255, 255, 65535)) ||
      (nzchar(fourth) && !(grepl("^[0-9]+$", fourth) && as.numeric(fourth) <= 65535))) {
    cli::cli_abort(c(
      "An msi cannot have the {.field app.version} {.val {version}}.",
      "i" = "Windows Installer takes a major and a minor number up to 255 and a patch number up to 65535.",
      "i" = "A prerelease or a build must be one number up to 65535, such as {.val 1.0.0-1}.",
      "i" = "Change the version, or remove {.val msi} from {.field build.formats}."
    ), class = "shinytauri_msi_version")
  }

  metadata <- app_metadata(config)
  texts <- list("app name" = app_name, app.author = metadata$author$name,
                app.homepage = metadata$homepage)
  outside <- lapply(texts, function(text) {
    chars <- unique(strsplit(enc2utf8(text %||% ""), "")[[1]])
    # There and back, since Windows turns a letter the code page lacks into a
    # similar one, such as \u0141 into L.
    back <- iconv(iconv(chars, "UTF-8", "CP1252"), "CP1252", "UTF-8")
    chars[is.na(back) | back != chars]
  })
  outside <- outside[lengths(outside) > 0]
  if (length(outside) > 0) {
    chars <- unique(unlist(outside))
    cli::cli_abort(c(
      "An msi cannot hold {cli::qty(chars)}{?this character/these characters} of {.field {names(outside)}}: {.val {chars}}",
      "i" = "Its text is limited to Windows code page 1252, which covers Western European languages.",
      "i" = "Change the text, or remove {.val msi} from {.field build.formats}: the {.file .exe} installer takes any text."
    ), class = "shinytauri_msi_text")
  }

  # The product name has neither `<` nor `"`.
  markup <- list("app name" = "&", app.author = "[&<\"]", app.homepage = "[&<\"]")
  broken <- names(markup)[mapply(function(text, pattern) any(grepl(pattern, text %||% "")),
                                 texts[names(markup)], markup)]
  if (length(broken) > 0) {
    characters <- c("&", "<", "\"")
    cli::cli_abort(c(
      "An msi cannot hold {.or {.val {characters}}} in {.field {broken}}.",
      "i" = "Change the text, or remove {.val msi} from {.field build.formats}: the {.file .exe} installer takes any text."
    ), class = "shinytauri_msi_text")
  }
  invisible(TRUE)
}

#' Warn about settings an installer does not follow
#'
#' @inheritParams check_msi_limits
#' @return `NULL`, invisibly. Warns with class
#'   * `shinytauri_msi_per_machine` when an msi is built with
#'     `installer.per_machine: false`.
#'   * `shinytauri_linux_package_name` when a deb or an rpm is built and the
#'     app's name has letters outside ASCII. Tauri makes the package name
#'     from it, and Debian allows only `a-z`, `0-9`, `+`, `-` and `.` there.
#'   * `shinytauri_license_html` when a Windows installer would show the
#'     source of an HTML license.
#' @keywords internal
warn_installer_settings <- function(bundles, app_name, config) {
  if ("msi" %in% bundles && isFALSE(config$installer$per_machine)) {
    cli::cli_warn(c(
      "The msi ignores {.code installer.per_machine: false}.",
      "i" = "An msi always installs for all users, which needs an administrator.",
      "i" = "The {.file .exe} installer still installs for the current user."
    ), class = "shinytauri_msi_per_machine")
  }

  packages <- intersect(bundles, c("deb", "rpm"))
  beyond_ascii <- gsub("[ -~]", "", enc2utf8(app_name))
  if (length(packages) > 0 && grepl("[\\p{L}\\p{N}]", beyond_ascii, perl = TRUE)) {
    cli::cli_warn(c(
      "The {.val {packages}} package{?s} may not install: {.val {app_name}} has letters outside ASCII.",
      "i" = "Tauri names the package after the app, and a package name takes only the letters a to z, digits and hyphens.",
      "i" = "Use a name without such letters for a Linux build."
    ), class = "shinytauri_linux_package_name")
  }

  license_file <- config$installer$license_file
  if (!is.null(installer_license_path(license_file, bundles)) &&
      tolower(tools::file_ext(license_file)) %in% c("html", "htm")) {
    cli::cli_warn(c(
      "The installer shows the HTML source of {.file {license_file}}.",
      "i" = "Tauri's Windows installers show text and RTF only.",
      "i" = "Set {.field installer.license_file} to a text or {.file .rtf} file."
    ), class = "shinytauri_license_html")
  }
  invisible(NULL)
}

#' Why WiX may have failed to make an msi
#'
#' The last step of an msi, WiX's `light.exe`, runs VBScript checks, and
#' fails when Windows lacks VBScript. It also fails on text that the msi's
#' code page cannot hold, with error LGHT0311. [check_msi_limits()] checks
#' the settings for that, but not the names of the app's files.
#'
#' @param args Character vector. The Tauri CLI's arguments.
#' @param output Character. What the CLI wrote to its error stream.
#' @return Character. A hint for the error message, or `NULL` when the build
#'   had no msi or failed elsewhere.
#' @keywords internal
msi_failure_hint <- function(args, output) {
  bundles <- strsplit(args[match("--bundles", args) + 1L], ",", fixed = TRUE)[[1]]
  if (!"msi" %in% bundles || !grepl("light.exe", output, fixed = TRUE)) {
    return(NULL)
  }
  if (grepl("LGHT0311", output, fixed = TRUE)) {
    "An msi cannot hold characters outside Windows code page 1252, also in the names of the app's files."
  } else {
    "An msi needs VBScript. If Windows lacks it, turn on the optional feature VBSCRIPT in the Windows settings."
  }
}

#' A name-based UUID
#'
#' @param name Character string.
#' @return Character string. The version 5 UUID of `name` in the DNS
#'   namespace, which is the same on every machine.
#' @keywords internal
uuid_v5 <- function(name) {
  dns <- as.raw(c(0x6b, 0xa7, 0xb8, 0x10, 0x9d, 0xad, 0x11, 0xd1,
                  0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8))
  hash <- cli::hash_raw_sha1(c(dns, charToRaw(enc2utf8(name))))
  bytes <- strtoi(substring(hash, seq(1, 31, 2), seq(2, 32, 2)), 16L)
  bytes[7] <- bitwOr(bitwAnd(bytes[7], 0x0fL), 0x50L)
  bytes[9] <- bitwOr(bitwAnd(bytes[9], 0x3fL), 0x80L)
  hex <- paste(sprintf("%02x", bytes), collapse = "")
  paste(substring(hex, c(1, 9, 13, 17, 21), c(8, 12, 16, 20, 32)), collapse = "-")
}
