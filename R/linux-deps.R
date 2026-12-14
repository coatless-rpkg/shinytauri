# What a Tauri 2.13 build needs on Linux. `names` holds
# alternatives, any of which satisfies the entry. The app indicator library is
# loaded at run time, and only for a tray: it is optional here, and required
# when a tray is configured (see check_linux_build_deps()). libxdo and libssl
# are no longer in Tauri 2.13's build tree, so they are not checked.
LINUX_BUILD_DEPS <- list(
  list(id = "pkg-config", label = "pkg-config", kind = "command",
       names = "pkg-config", min_version = NULL, required = TRUE,
       apt = "pkg-config", dnf = "pkgconf-pkg-config"),
  list(id = "cc", label = "a C compiler", kind = "command",
       names = "cc", min_version = NULL, required = TRUE,
       apt = "build-essential", dnf = "gcc"),
  list(id = "webkit", label = "WebKitGTK 4.1", kind = "pkg-config",
       names = "webkit2gtk-4.1", min_version = "2.40", required = TRUE,
       apt = "libwebkit2gtk-4.1-dev", dnf = "webkit2gtk4.1-devel"),
  list(id = "dbus", label = "D-Bus", kind = "pkg-config",
       names = "dbus-1", min_version = "1.6", required = TRUE,
       apt = "libdbus-1-dev", dnf = "dbus-devel"),
  list(id = "rsvg", label = "librsvg", kind = "pkg-config",
       names = "librsvg-2.0", min_version = NULL, required = TRUE,
       apt = "librsvg2-dev", dnf = "librsvg2-devel"),
  list(id = "file", label = "file", kind = "command",
       names = "file", min_version = NULL, required = TRUE,
       apt = "file", dnf = "file"),
  list(id = "appindicator", label = "an app indicator library", kind = "pkg-config",
       names = c("ayatana-appindicator3-0.1", "appindicator3-0.1"),
       min_version = NULL, required = FALSE,
       apt = "libayatana-appindicator3-dev", dnf = "libappindicator-gtk3-devel"),
  list(id = "patchelf", label = "patchelf", kind = "command",
       names = "patchelf", min_version = NULL, required = TRUE,
       apt = "patchelf", dnf = "patchelf")
)

# The package manager family of each distribution ID that shinytauri can name
# packages for
LINUX_DISTRO_FAMILIES <- c(debian = "apt", ubuntu = "apt",
                           fedora = "dnf", rhel = "dnf", centos = "dnf")

#' Whether a command is on PATH
#'
#' @param name Character string. The command.
#' @return Logical.
#' @keywords internal
linux_has_command <- function(name) {
  nzchar(Sys.which(name))
}

#' Whether pkg-config finds a module
#'
#' @param module Character string. A pkg-config module such as
#'   `"webkit2gtk-4.1"`.
#' @param min_version Character string. The oldest version that counts, or
#'   `NULL` for any.
#' @return Logical. `TRUE` when `pkg-config --exists` (or
#'   `--atleast-version=<min_version>`) succeeds for `module`.
#' @keywords internal
pkg_config_has <- function(module, min_version = NULL) {
  check <- if (!is.null(min_version)) paste0("--atleast-version=", min_version) else "--exists"
  run_command_safe("pkg-config", c(check, module))$status == 0
}

#' The package manager family of a Linux distribution
#'
#' Reads `ID`, then the words of `ID_LIKE`, from an os-release file, and takes
#' the first one it knows.
#'
#' @param os_release Character string. Path to the os-release file.
#' @return `"apt"` (Debian, Ubuntu), `"dnf"` (Fedora, RHEL, CentOS), or
#'   `NA_character_` for any other distribution or a missing file.
#' @keywords internal
linux_distro_family <- function(os_release = "/etc/os-release") {
  if (!file.exists(os_release)) return(NA_character_)
  lines <- readLines(os_release, warn = FALSE)
  field <- function(key) {
    prefix <- paste0("^", key, "=")
    trimws(gsub("[\"']", "", sub(prefix, "", grep(prefix, lines, value = TRUE))))
  }
  ids <- unlist(strsplit(c(field("ID"), field("ID_LIKE")), "\\s+"))
  families <- LINUX_DISTRO_FAMILIES[ids]
  families <- families[!is.na(families)]
  if (length(families) == 0) NA_character_ else unname(families[[1]])
}

#' Check the Linux packages a Tauri build needs
#'
#' Probes each entry of `LINUX_BUILD_DEPS`: a command on `PATH`, or a
#' pkg-config module at its minimum version. Without `pkg-config`, every
#' pkg-config entry counts as missing.
#'
#' @param os_release Character string. Path to the os-release file, which
#'   names the distribution.
#' @param tray Logical. Whether the app has a tray, which makes the app
#'   indicator library a required entry.
#' @return A list:
#'   * `family`: the result of [linux_distro_family()].
#'   * `missing`, `optional_missing`: ids of the missing required and optional
#'     entries, in table order.
#'   * `hint`, `optional_hint`: one `"sudo apt install <pkgs>"` or
#'     `"sudo dnf install <pkgs>"` line for each, or `NULL` for an unknown
#'     family or nothing missing.
#'   * `requirements`: what is missing, as `"<module> >= <min>"`,
#'     `"<module>"` or `"<command>"`, for messages on an unknown distribution.
#' @keywords internal
check_linux_build_deps <- function(os_release = "/etc/os-release", tray = FALSE) {
  family <- linux_distro_family(os_release)
  has_pkg_config <- linux_has_command("pkg-config")
  present <- vapply(LINUX_BUILD_DEPS, function(dep) {
    if (dep$kind == "command") {
      any(vapply(dep$names, linux_has_command, logical(1)))
    } else {
      has_pkg_config &&
        any(vapply(dep$names, pkg_config_has, logical(1), min_version = dep$min_version))
    }
  }, logical(1))
  ids <- vapply(LINUX_BUILD_DEPS, `[[`, character(1), "id")
  required <- vapply(LINUX_BUILD_DEPS, `[[`, logical(1), "required") |
    (tray & ids == "appindicator")
  missing_required <- LINUX_BUILD_DEPS[!present & required]
  missing_optional <- LINUX_BUILD_DEPS[!present & !required]
  requirements <- vapply(missing_required, function(dep) {
    wanted <- if (is.null(dep$min_version)) dep$names else paste(dep$names, ">=", dep$min_version)
    paste(wanted, collapse = " or ")
  }, character(1))

  list(
    family = family,
    missing = ids[!present & required],
    optional_missing = ids[!present & !required],
    hint = linux_install_hint(missing_required, family),
    optional_hint = linux_install_hint(missing_optional, family),
    requirements = requirements
  )
}

#' One install command for some Linux build requirements
#'
#' @param deps List. Entries of `LINUX_BUILD_DEPS`.
#' @param family Character string. `"apt"`, `"dnf"` or `NA`.
#' @return Character string such as `"sudo apt install patchelf"`, or `NULL`
#'   when `deps` is empty or `family` is not `"apt"` or `"dnf"`.
#' @keywords internal
linux_install_hint <- function(deps, family) {
  if (length(deps) == 0 || !family %in% c("apt", "dnf")) return(NULL)
  packages <- vapply(deps, function(dep) dep[[family]], character(1))
  paste("sudo", family, "install", paste(packages, collapse = " "))
}

#' Labels of Linux build requirements
#'
#' @param ids Character vector. Entry ids from `LINUX_BUILD_DEPS`, such as
#'   the `missing` field of [check_linux_build_deps()].
#' @return Character vector of their labels, such as `"WebKitGTK 4.1"`.
#' @keywords internal
linux_build_dep_labels <- function(ids) {
  all_ids <- vapply(LINUX_BUILD_DEPS, `[[`, character(1), "id")
  vapply(LINUX_BUILD_DEPS[match(ids, all_ids)], `[[`, character(1), "label")
}
