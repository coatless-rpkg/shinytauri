test_that("run_command_safe preserves the inherited env and handles values with spaces", {
  skip_on_os("windows")
  res <- run_command_safe(
    "sh",
    c("-c", "echo \"FOO=[$FOO]\"; test -n \"$PATH\" && echo HASPATH=yes"),
    env = c("current", FOO = "a b c")
  )
  expect_equal(res$status, 0L)
  expect_match(res$stdout, "FOO=[a b c]", fixed = TRUE)  # space-bearing value intact
  expect_match(res$stdout, "HASPATH=yes", fixed = TRUE)  # inherited PATH survived
})

test_that("package code does not call withr, which is only suggested", {
  ns <- asNamespace("shinytauri")
  fns <- Filter(is.function, mget(ls(ns, all.names = TRUE), envir = ns))
  uses_withr <- vapply(
    fns,
    function(f) any(grepl("withr::", deparse(f), fixed = TRUE)),
    logical(1)
  )
  expect_equal(names(fns)[uses_withr], character(0))
})

test_that("run_command_safe reports a missing command as failure without throwing", {
  res <- run_command_safe("shinytauri-no-such-command-xyz", "--version")
  expect_true(is.list(res))
  expect_false(res$status == 0)
})
