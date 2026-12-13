# Moved from shinyelectron afb9f1e R/install-nodejs.R:96-110.

#' Compute SHA256 checksum
#'
#' Uses tools::sha256sum() to compute SHA256 hash.
#'
#' @param file_path Character path to file
#' @return Character SHA256 hash, or NULL if unable to compute
#' @keywords internal
compute_sha256 <- function(file_path) {
  tryCatch({
    hash <- tools::sha256sum(file_path)
    unname(hash)
  }, error = function(e) {
    NULL
  })
}
