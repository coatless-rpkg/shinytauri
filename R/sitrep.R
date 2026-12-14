#' Initialize a sitrep results list with the standard shape
#'
#' Each sitrep function accumulates issues and recommendations as it
#' runs. This helper ensures all sitrep results expose the same two
#' fields so the top-level `sitrep_shinytauri()` aggregator can
#' iterate over them uniformly.
#'
#' @param extra Named list of additional fields to merge in.
#' @return List with `issues` and `recommendations` character vectors
#'   plus any extras.
#' @keywords internal
new_sitrep_results <- function(extra = list()) {
  c(list(issues = character(0), recommendations = character(0)), extra)
}

#' Complete Situation Report
#'
#' Runs all diagnostic checks and provides a comprehensive report of your
#' shinytauri setup.
#'
#' @param project_dir Character or `NULL`. The exported project to check too.
#'   The default, `NULL`, checks the current directory when it holds one and
#'   otherwise leaves this part out.
#' @param verbose Logical. Whether to print detailed output. Default is TRUE.
#'
#' @return Invisibly returns a list with all diagnostic information.
#'
#' @examplesIf interactive()
#' # Complete diagnostic check of the current setup
#' sitrep_shinytauri()
#'
#' # Get results as a list, without printing
#' results <- sitrep_shinytauri(verbose = FALSE)
#'
#' # Check an exported project too
#' sitrep_shinytauri(tempdir())
#'
#' @export
sitrep_shinytauri <- function(project_dir = NULL, verbose = TRUE) {
  if (verbose) {
    cli::cli_h1("Complete shinytauri Diagnostic Report")
    cli::cli_rule()
  }

  results <- list()

  # Run all diagnostic checks
  results$system <- sitrep_tauri_system(verbose = verbose)

  if (verbose) cli::cli_rule()
  results$dependencies <- sitrep_tauri_dependencies(verbose = verbose)

  if (verbose) cli::cli_rule()
  results$build_tools <- sitrep_tauri_build_tools(verbose = verbose)

  if (verbose) cli::cli_rule()
  # Without an exported project there is nothing wrong: a new user has none.
  if (is.null(project_dir) &&
      !any(file.exists("src-tauri/tauri.conf.json", "resources/shinytauri.json"))) {
    results$project <- new_sitrep_results(list(project_dir = NULL, is_tauri_project = FALSE))
    if (verbose) {
      cli::cli_h1("Project Report")
      cli::cli_alert_info("No exported project here. To check one, name its {.file tauri-app} folder in {.arg project_dir}.")
    }
  } else {
    results$project <- sitrep_tauri_project(project_dir = project_dir %||% ".", verbose = verbose)
  }

  # Overall summary
  if (verbose) {
    cli::cli_rule()
    cli::cli_h1("Overall Summary")

    total_issues <- length(results$system$issues) +
      length(results$dependencies$issues) +
      length(results$build_tools$issues) +
      length(results$project$issues)

    if (total_issues == 0) {
      cli::cli_alert_success("All systems ready! You should be able to build Tauri apps successfully")
    } else {
      cli::cli_alert_warning("Found {total_issues} total issue{?s} that may prevent successful builds")

      # Collect all recommendations
      all_recommendations <- c(
        results$system$recommendations,
        results$dependencies$recommendations,
        results$build_tools$recommendations,
        results$project$recommendations
      )

      if (length(all_recommendations) > 0) {
        cli::cli_h2("Priority Actions")
        for (i in seq_along(all_recommendations)) {
          cli::cli_alert_info("{i}. {all_recommendations[i]}")
        }
      }
    }
  }

  invisible(results)
}
