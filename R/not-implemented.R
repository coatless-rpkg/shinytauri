#' Stop because a function is not implemented yet
#'
#' For arguments and functions kept for settings that work in shinyelectron
#' and are not supported here yet.
#'
#' @param what Character string. Name of the function that is not
#'   implemented, without parentheses.
#' @param detail Character string. A sentence that says what is missing.
#' @param call Environment. The call to name in the error. Default is the
#'   caller's.
#'
#' @return Does not return. Stops with an error of class
#'   `shinytauri_not_implemented`, whose field `what` holds the argument of
#'   the same name.
#' @keywords internal
abort_not_implemented <- function(what, detail,
                                  call = rlang::caller_env()) {
  cli::cli_abort(
    c(
      "{.fn {what}} is not implemented yet in this development version of shinytauri.",
      "i" = "{detail}"
    ),
    class = "shinytauri_not_implemented",
    what = what,
    call = call
  )
}
