# Moved from shinyelectron afb9f1e R/build-package-json.R:274-440.

#' Project path of the Windows installer license
#'
#' The license file is copied into the generated project's build resources
#' under a fixed name. Names that electron-builder finds on its own, such as
#' `license.txt` or `eula.txt`, are avoided because they would also add the
#' license to other targets, for example as a Linux AppImage EULA. The
#' extension is kept (lowercased) since electron-builder shows `.html`
#' licenses differently from plain text and RTF. electron-builder only
#' recognizes the `.html` suffix, so `.htm` becomes `.html`; a file without
#' an extension is treated as plain text.
#'
#' @param license_file Character. Path to the license file.
#' @return Character. The license path relative to the Electron project.
#' @keywords internal
installer_license_path <- function(license_file) {
  ext <- tolower(tools::file_ext(license_file))
  if (!nzchar(ext)) {
    ext <- "txt"
  } else if (ext == "htm") {
    ext <- "html"
  }
  paste0("build/installer-license.", ext)
}

#' Project path of the app icon
#'
#' [copy_brand_assets()] copies the app icon into the generated project
#' under this name, and package.json and `main.js` refer to the copy. The
#' extension is kept, lowercased: up to version 26.14, electron-builder
#' recognizes the format of an icon file only by a lower-case extension, and
#' stops the build when asked to make a Linux icon set from a file named,
#' say, `icon.PNG`.
#'
#' @param icon Character. Path to the app icon.
#' @return Character. The icon path relative to the Electron project, such
#'   as `"assets/icon.png"`.
#' @keywords internal
icon_asset_path <- function(icon) {
  paste0("assets/icon.", tolower(tools::file_ext(icon)))
}

#' Width and height of a PNG image
#'
#' Reads them from the IHDR chunk at the start of the file, which follows the
#' 8-byte PNG signature. [validate_icon()] and [write_tauri_icons()] need both
#' sides: Tauri's `icon` command refuses a non-square image unless it is told
#' how to fit it, and [icon_size()] gives only the shorter side.
#'
#' @param path Character. Path to the file.
#' @return Named numeric vector, `c(width = , height = )` in pixels. Both are
#'   `NA` when the file cannot be read or does not start as a PNG does.
#' @keywords internal
png_dimensions <- function(path) {
  bytes <- tryCatch(readBin(path, "raw", n = 24L),
                    error = function(e) raw(0),
                    warning = function(w) raw(0))
  png_signature <- as.raw(c(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a))
  if (length(bytes) < 24L || !identical(bytes[1:8], png_signature) ||
      !identical(bytes[13:16], charToRaw("IHDR"))) {
    return(c(width = NA_real_, height = NA_real_))
  }
  # A 4-byte big-endian unsigned integer
  number <- function(b) sum(as.numeric(b) * 256^(3:0))
  c(width = number(bytes[17:20]), height = number(bytes[21:24]))
}

#' Size of an icon file's image
#'
#' Reads the header of the file: the width and height of a PNG (see
#' [png_dimensions()]), the images listed in an `.ico` file, and, in an
#' `.icns` file, the PNG images of 256x256 pixels or more.
#'
#' @param icon Character. Path to the app icon.
#' @return Numeric. The side, in pixels, of the largest square image the
#'   file gives: the shorter side of a PNG, or the largest image of an
#'   `.ico` file or of those in an `.icns` file (0 when there are none).
#'   `NA` when the file cannot be read as the format its extension names.
#' @keywords internal
icon_size <- function(icon) {
  bytes <- tryCatch(readBin(icon, "raw", n = file.size(icon)),
                    error = function(e) raw(0),
                    warning = function(w) raw(0))
  n <- length(bytes)
  png_signature <- as.raw(c(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a))
  # A big-endian unsigned integer
  number <- function(b) sum(as.numeric(b) * 256^(rev(seq_along(b)) - 1))

  switch(tolower(tools::file_ext(icon)),
    png = min(png_dimensions(icon)),
    ico = {
      if (n < 6 || !identical(bytes[1:4], as.raw(c(0, 0, 1, 0)))) {
        return(NA_real_)
      }
      # The header ends with the number of images, little-endian. A 16-byte
      # entry per image follows. It starts with the width and the height,
      # where 0 stands for 256.
      count <- as.numeric(bytes[5]) + 256 * as.numeric(bytes[6])
      count <- min(count, (n - 6) %/% 16)
      at <- 6 + 16 * (seq_len(count) - 1)
      width <- as.numeric(bytes[at + 1])
      height <- as.numeric(bytes[at + 2])
      width[width == 0] <- 256
      height[height == 0] <- 256
      max(pmin(width, height), 0)
    },
    icns = {
      if (n < 8 || !identical(bytes[1:4], charToRaw("icns"))) {
        return(NA_real_)
      }
      # After the 8-byte header, each entry has a 4-byte type and a 4-byte
      # length that counts those 8 bytes too, then the image data.
      large <- c(ic08 = 256, ic13 = 256, ic09 = 512, ic14 = 512, ic10 = 1024)
      size <- 0
      at <- 9
      while (at + 7 <= n) {
        type <- bytes[at:(at + 3)]
        type <- if (all(type != 0)) rawToChar(type) else ""
        entry_length <- number(bytes[(at + 4):(at + 7)])
        if (entry_length < 8) {
          return(NA_real_)
        }
        is_png <- entry_length >= 16 &&
          identical(bytes[at + 8:15], png_signature)
        if (type %in% names(large) && is_png) {
          size <- max(size, large[[type]])
        }
        at <- at + entry_length
      }
      size
    },
    NA_real_
  )
}
