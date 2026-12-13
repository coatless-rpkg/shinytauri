#' Determine the backend for an app type and runtime strategy
#'
#' The name goes into `shinytauri.json` as `backend`, which tells the wrapper
#' how to serve the app.
#'
#' @param app_type Character string. The app type.
#' @param runtime_strategy Character string. The resolved runtime strategy.
#' @return Character string. The backend: `"shinylive"`, `"native-r"`,
#'   `"native-py"` or `"container"`.
#' @keywords internal
resolve_backend_module <- function(app_type, runtime_strategy) {
  switch(runtime_strategy,
    "shinylive" = "shinylive",
    "system" = , "bundled" = , "auto-download" = {
      if (grepl("^r-", app_type)) "native-r" else "native-py"
    },
    "container" = "container",
    cli::cli_abort(c(
      "Unknown runtime strategy: {.val {runtime_strategy}}",
      "i" = "Valid strategies: {.val {c('system', 'bundled', 'auto-download', 'container', 'shinylive')}}",
      "i" = "Set in {.arg runtime_strategy} or {.field build.runtime_strategy} in {.file _shinytauri.yml}"
    ))
  )
}
