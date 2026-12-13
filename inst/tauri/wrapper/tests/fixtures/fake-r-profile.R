.libPaths(.Library)
if (nzchar(Sys.getenv("FAKE_PROFILE_RAN"))) cat("ran\n", file = Sys.getenv("FAKE_PROFILE_RAN"), append = TRUE)
if (nzchar(Sys.getenv("FAKE_PROFILE_FAILS")) && nzchar(Sys.getenv("FAKE_CHILD"))) stop("this profile is broken")
.fake <- new.env()
.fake$world <- list(
  chain = list(
    imports = c(topA = "readyB", readyB = "srcOnlyC", srcOnlyC = NA),
    versions = c(topA = "1.0", readyB = "1.0", srcOnlyC = "1.0"),
    binary = c("topA", "readyB"), installed = character(0)),
  outdated = list(
    imports = c(topX = "oldDep (>= 2.0)", oldDep = NA),
    versions = c(topX = "1.0", oldDep = "2.0"),
    binary = "topX", installed = c(oldDep = "1.0")),
  sourcefirst = list(
    imports = c(topS = "readyB", readyB = "srcOnlyC", srcOnlyC = NA),
    versions = c(topS = "1.0", readyB = "1.0", srcOnlyC = "1.0"),
    binary = "readyB", installed = character(0)),
  sourcechain = list(
    imports = c(topS = "readyB", readyB = "srcOnlyC", srcOnlyC = "srcOnlyD", srcOnlyD = NA),
    versions = c(topS = "1.0", readyB = "1.0", srcOnlyC = "1.0", srcOnlyD = "1.0"),
    binary = "readyB", installed = character(0)),
  newer = list(
    imports = c(topN = "pureP, compC", pureP = NA, compC = NA),
    versions = c(topN = "1.0", pureP = "1.1", compC = "1.1"),
    bversions = c(topN = "1.0", pureP = "1.0", compC = "1.0"),
    compiled = c("topN", "compC"),
    binary = c("topN", "pureP", "compC"), installed = character(0)),
  compiledsource = list(
    imports = c(topZ = "compS, pureS", compS = NA, pureS = NA),
    versions = c(topZ = "1.0", compS = "1.0", pureS = "1.0"),
    compiled = "compS",
    binary = "topZ", installed = character(0)),
  basereq = list(
    imports = c(topB = "methods (>= 99.0)"),
    versions = c(topB = "1.0"),
    binary = "topB", installed = character(0))
)[[Sys.getenv("FAKE_WORLD", "chain")]]
.fake$installed <- c(base = "4.6.0", methods = "4.6.0", utils = "4.6.0", .fake$world$installed)
.fake$bversions <- if (is.null(.fake$world$bversions)) .fake$world$versions else .fake$world$bversions
if (nzchar(Sys.getenv("FAKE_PKG_TYPE"))) {
  .Platform <- utils::modifyList(base::.Platform, list(pkgType = Sys.getenv("FAKE_PKG_TYPE")))
}
available.packages <- function(repos = NULL, type = getOption("pkgType"), ...) {
  w <- .fake$world
  binary <- identical(type, "binary")
  pkgs <- if (binary) w$binary else names(w$imports)
  versions <- if (binary) .fake$bversions else w$versions
  m <- cbind(Package = pkgs, Version = unname(versions[pkgs]), Depends = NA,
             Imports = unname(w$imports[pkgs]), LinkingTo = NA,
             NeedsCompilation = ifelse(pkgs %in% w$compiled, "yes", "no"))
  rownames(m) <- pkgs
  m
}
installed.packages <- function(...) {
  v <- .fake$installed
  m <- cbind(Package = names(v), Version = unname(v),
             Priority = ifelse(names(v) %in% c("base", "methods", "utils"), "base", NA))
  rownames(m) <- names(v)
  m
}
install.packages <- function(pkgs, ..., type = "default") {
  log <- Sys.getenv("FAKE_LOG")
  if (nzchar(log)) cat(sprintf("%s %s\n", type, paste(pkgs, collapse = ",")), file = log, append = TRUE)
  from_source <- !identical(type, "binary")
  if (from_source && length(pkgs) > 1) {
    pkgs <- utils:::.find_install_order(pkgs, utils:::.make_dependency_list(pkgs, available.packages()))
  }
  for (p in setdiff(intersect(pkgs, names(.fake$world$imports)), Sys.getenv("FAKE_SKIP"))) {
    had <- p %in% names(.fake$installed)
    before <- .fake$installed[p]
    .fake$installed[p] <- if (from_source) .fake$world$versions[[p]] else .fake$bversions[[p]]
    loaded <- if (from_source) tryCatch({ loadNamespace(p); TRUE }, error = function(e) {
      message("Error: package or namespace load failed for '", p, "': ", conditionMessage(e))
      FALSE
    }) else TRUE
    if (!loaded) {
      message("installation of package '", p, "' had non-zero exit status")
      if (had) .fake$installed[p] <- before else .fake$installed <- .fake$installed[names(.fake$installed) != p]
    }
  }
  seen <- Sys.getenv("FAKE_SEEN")
  if (nzchar(seen)) {
    Sys.setenv(FAKE_CHILD = "1")
    on.exit(Sys.unsetenv("FAKE_CHILD"))
    system2(file.path(R.home("bin"), "Rscript"), c("-e", shQuote(sprintf(
      "writeLines(normalizePath(.libPaths(), winslash = '/'), '%s')", seen))))
  }
  invisible()
}
loadNamespace <- function(package, ...) {
  if (is.na(.fake$installed[package])) {
    stop(sprintf("there is no package called '%s'", package), call. = FALSE)
  }
  spec <- .fake$world$imports[package]
  if (is.na(spec)) return(invisible())
  for (s in trimws(strsplit(spec, ",", fixed = TRUE)[[1]])) {
    parts <- strsplit(s, " (>= ", fixed = TRUE)[[1]]
    loadNamespace(parts[1])
    if (length(parts) == 2) {
      min <- sub(")", "", parts[2], fixed = TRUE)
      have <- .fake$installed[[parts[1]]]
      if (package_version(have) < min) {
        stop(sprintf("namespace '%s' %s is being loaded, but >= %s is required",
                     parts[1], have, min), call. = FALSE)
      }
    }
  }
  invisible()
}
