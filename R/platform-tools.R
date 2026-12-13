#' Where the Xcode command line tools are
#'
#' The active developer directory, which `xcode-select -p` prints: the
#' Command Line Tools, or an Xcode app that carries them.
#'
#' @return Character string. The trimmed output of `xcode-select -p`, or
#'   `NULL` when it fails or prints nothing.
#' @keywords internal
xcode_clt_path <- function() {
  result <- run_command_safe("xcode-select", "-p")
  path <- trimws(result$stdout)
  if (result$status != 0 || !nzchar(path)) NULL else path
}

#' Where the Visual Studio Installer keeps vswhere
#'
#' @return Character string. `vswhere.exe` under
#'   `%ProgramFiles(x86)%\Microsoft Visual Studio\Installer`.
#' @keywords internal
vswhere_path <- function() {
  file.path(Sys.getenv("ProgramFiles(x86)", "C:/Program Files (x86)"),
            "Microsoft Visual Studio", "Installer", "vswhere.exe")
}

#' Find the MSVC C++ x64 build tools
#'
#' Asks `vswhere` for the newest Visual Studio installation, of any product,
#' that has the `Microsoft.VisualStudio.Component.VC.Tools.x86.x64` component.
#'
#' @param vswhere Character string. Path to `vswhere.exe`.
#' @return Character string. The installation path, or `NULL` when `vswhere`
#'   is absent, fails or prints nothing.
#' @keywords internal
find_msvc <- function(vswhere = vswhere_path()) {
  if (!file.exists(vswhere)) return(NULL)
  result <- run_command_safe(vswhere, c(
    "-latest", "-products", "*",
    "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
    "-property", "installationPath"
  ))
  if (result$status != 0) return(NULL)
  lines <- trimws(strsplit(result$stdout, "\n", fixed = TRUE)[[1]])
  lines <- lines[nzchar(lines)]
  if (length(lines) == 0) NULL else lines[[1]]
}

#' The installed WebView2 runtime version
#'
#' Reads `pv` from the WebView2 client key under EdgeUpdate: the 32-bit view
#' of `HKLM`, then `HKLM`, then `HKCU`. It stops at the first key with a
#' version; a `pv` of `0.0.0.0` means not installed.
#'
#' @return Character string such as `"131.0.2903.112"`, or `NULL`.
#' @keywords internal
webview2_version <- function() {
  key <- "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
  clients <- c(
    "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients",
    "HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients",
    "HKCU\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients"
  )
  for (client in clients) {
    result <- run_command_safe("reg", c("query", paste0(client, "\\", key), "/v", "pv"))
    if (result$status != 0) next
    found <- regexec("pv\\s+REG_SZ\\s+([0-9.]+)", result$stdout, perl = TRUE)
    version <- regmatches(result$stdout, found)[[1]]
    if (length(version) == 2 && version[[2]] != "0.0.0.0") return(version[[2]])
  }
  NULL
}
