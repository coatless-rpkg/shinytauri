#' Build Tools Situation Report
#'
#' Checks the platform build tools that Tauri needs: the Xcode Command Line
#' Tools on macOS; the Microsoft C++ Build Tools and the WebView2 runtime on
#' Windows, and clang on Windows on ARM64; the system libraries and tools on
#' Linux.
#'
#' @param verbose Logical. Whether to print detailed output. Default is TRUE.
#'
#' @return Invisibly returns a list with build tools information: `issues`,
#'   `recommendations`, `platform`, and `tools`. On macOS, `tools$xcode` is
#'   `TRUE` when the Command Line Tools are found. On Windows, `tools$msvc` is
#'   `TRUE` when the C++ Build Tools are found, `tools$msvc_path` is where,
#'   `tools$webview2` is the WebView2 runtime version, or `NULL`, and
#'   `tools$installers` is the list from `windows_installer_tools()`; on an
#'   ARM64 machine, `tools$clang` is `TRUE` when clang is found and
#'   `tools$clang_path` is the clang a build would use. On
#'   Linux, `tools$family` is the package manager family (`"apt"`, `"dnf"`
#'   or `NA`), and `tools$missing` and `tools$optional_missing` are the ids of
#'   the required and optional requirements that are missing, such as
#'   `"webkit"`.
#'
#' @examplesIf interactive()
#' # Starts Rust and the Tauri CLI to ask for their versions
#' sitrep_tauri_build_tools()
#'
#' @export
sitrep_tauri_build_tools <- function(verbose = TRUE) {
  if (verbose) {
    cli::cli_h1("Build Tools Report")
  }

  platform <- detect_current_platform()

  results <- new_sitrep_results(list(
    platform = platform,
    tools = list()
  ))

  if (verbose) {
    cli::cli_alert_info("Checking build tools for platform: {platform}")
  }

  if (platform == "mac") {
    xcode_found <- !is.null(xcode_clt_path())
    results$tools$xcode <- xcode_found

    if (xcode_found) {
      if (verbose) {
        cli::cli_alert_success("Xcode Command Line Tools: Found")
      }
    } else {
      results$issues <- c(results$issues, "Xcode Command Line Tools not found")
      results$recommendations <- c(results$recommendations,
                                   "Install Xcode Command Line Tools with: xcode-select --install")
      if (verbose) {
        cli::cli_alert_warning("Xcode Command Line Tools: Not found")
      }
    }

  } else if (platform == "win") {
    msvc <- find_msvc()
    results$tools$msvc <- !is.null(msvc)

    if (!is.null(msvc)) {
      results$tools$msvc_path <- msvc
      if (verbose) {
        cli::cli_alert_success("MSVC Build Tools: Found at {.path {msvc}}")
      }
    } else {
      results$issues <- c(results$issues, "MSVC Build Tools not found")
      results$recommendations <- c(results$recommendations,
                                   "Install the Microsoft C++ Build Tools (Desktop development with C++) from https://visualstudio.microsoft.com/visual-cpp-build-tools/")
      if (verbose) {
        cli::cli_alert_warning("MSVC Build Tools: Not found")
      }
    }

    # A build for this machine compiles ring's C code with clang.
    if (identical(detect_current_arch(), "arm64")) {
      clang <- find_arm64_clang()
      results$tools$clang <- !is.null(clang)

      if (!is.null(clang)) {
        results$tools$clang_path <- clang
        if (verbose) {
          cli::cli_alert_success("clang: Found at {.path {clang}}")
        }
      } else {
        results$issues <- c(results$issues, "clang not found (needed to build for Windows on ARM64)")
        results$recommendations <- c(results$recommendations,
                                     "Add Visual Studio's VC\\Tools\\Llvm\\x64\\bin (or ARM64\\bin) folder to PATH, or install LLVM with its add-to-PATH option.")
        if (verbose) {
          cli::cli_alert_warning("clang: Not found (needed to build for Windows on ARM64)")
        }
      }
    }

    # Not needed to build: the Windows installer can bootstrap it
    webview2 <- webview2_version()
    results$tools["webview2"] <- list(webview2)

    if (!is.null(webview2)) {
      if (verbose) {
        cli::cli_alert_success("WebView2 runtime: {webview2}")
      }
    } else {
      results$recommendations <- c(results$recommendations,
                                   "Install the WebView2 runtime from https://developer.microsoft.com/microsoft-edge/webview2/")
      if (verbose) {
        cli::cli_alert_info("WebView2 runtime: Not found (needed to run Tauri apps on this machine)")
      }
    }

    # Tauri downloads NSIS and WiX itself, and only an msi needs VBScript, so
    # none of these is an issue.
    installers <- windows_installer_tools()
    results$tools$installers <- installers
    if (verbose) {
      if (!is.null(installers$makensis)) {
        cli::cli_alert_info("NSIS (.exe installer): {.path {installers$makensis}}, used instead of the 3.13 that Tauri downloads")
      } else if (installers$nsis) {
        cli::cli_alert_info("NSIS (.exe installer): downloaded by Tauri")
      } else {
        cli::cli_alert_info("NSIS (.exe installer): the first build downloads it (2 MB)")
      }
      if (installers$wix) {
        cli::cli_alert_info("WiX (msi): downloaded by Tauri")
      } else {
        cli::cli_alert_info("WiX (msi): the first msi build downloads it (41 MB)")
      }
      if (installers$vbscript) {
        cli::cli_alert_info("VBScript (msi): Found")
      } else {
        cli::cli_alert_info("VBScript (msi): Not found (an msi needs the optional Windows feature VBSCRIPT)")
      }
    }

  } else if (platform == "linux") {
    deps <- check_linux_build_deps()
    results$tools$family <- deps$family
    results$tools$missing <- deps$missing
    results$tools$optional_missing <- deps$optional_missing

    if (length(deps$missing) == 0) {
      if (verbose) {
        cli::cli_alert_success("Linux build libraries: Found")
      }
    } else {
      results$issues <- c(results$issues, "Linux build libraries missing")
      results$recommendations <- c(results$recommendations,
        if (!is.null(deps$hint)) {
          paste0("Install them with: ", deps$hint)
        } else {
          paste0("Install the packages that provide: ", paste(deps$requirements, collapse = ", "))
        })
      if (verbose) {
        labels <- linux_build_dep_labels(deps$missing)
        cli::cli_alert_warning("Linux build libraries: Missing {labels}")
      }
    }

    if (length(deps$optional_missing) > 0) {
      if (!is.null(deps$optional_hint)) {
        results$recommendations <- c(results$recommendations,
                                     paste0("Optional packages: ", deps$optional_hint))
      }
      if (verbose) {
        optional_labels <- linux_build_dep_labels(deps$optional_missing)
        cli::cli_alert_info("Optional Linux packages: Missing {optional_labels}")
      }
    }
  }

  # Summary
  if (verbose) {
    if (length(results$issues) == 0) {
      cli::cli_alert_success("Build tools ready")
    } else {
      cli::cli_alert_warning("Found {length(results$issues)} build tool issue{?s}")

      if (length(results$recommendations) > 0) {
        cli::cli_h2("Recommendations")
        for (rec in results$recommendations) {
          cli::cli_alert_info("{rec}")
        }
      }
    }
  }

  invisible(results)
}
