# The fixtures R writes and the wrapper's tests read.

# A file of the wrapper's tests, or "" when the installed package has none:
# .Rbuildignore drops the wrapper's tests/ from the package.
wrapper_fixture <- function(name) {
  system.file("tauri", "wrapper", "tests", "fixtures", name, package = "shinytauri")
}

# The lines of the dependencies.json that a system app with shiny and
# Biostrings gets when Bioconductor 3.24 is chosen per user: the code that
# wrote inst/tauri/wrapper/tests/fixtures/dependencies-bioc-per-user.json.
# The release table is that of inst/tauri/wrapper/tests/fixtures/bioc-config.yaml
# with pkgcache's `future` row 3.26 for R 4.7.
bioc_fixture_lines <- function() {
  map <- data.frame(
    bioc_version = c("3.18", "3.19", "3.20", "3.21", "3.22", "3.23", "3.24", "3.25", "3.26"),
    r_version = c("4.3", "4.4", "4.4", "4.5", "4.5", "4.6", "4.6", "4.7", "4.7"),
    bioc_status = c(rep("out-of-date", 6), "release", "devel", "future")
  )
  json <- testthat::with_mocked_bindings(
    generate_dependency_manifest(
      c("shiny", "Biostrings"), "r",
      repos = list("https://cloud.r-project.org"),
      bioconductor = list(release = "3.24", per_user = TRUE)
    ),
    bioc_version_map_safe = function() map,
    query_sysreqs = function(...) character(0),
    .package = "shinytauri"
  )
  path <- withr::local_tempfile(fileext = ".json")
  writeLines(json, path)
  readLines(path)
}
