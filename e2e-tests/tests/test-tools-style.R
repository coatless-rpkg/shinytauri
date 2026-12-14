testthat::local_edition(3)

test_that("the smoke scripts and their tests never assign with <<- or ->>", {
  files <- c(list.files("..", pattern = "\\.R$", full.names = TRUE),
             list.files(".", pattern = "\\.R$", full.names = TRUE))
  global <- vapply(files, function(f) {
    data <- utils::getParseData(parse(f, keep.source = TRUE))
    any(data$text %in% c("<<-", "->>"))
  }, logical(1))
  expect_gte(length(files), 5L)
  expect_equal(names(global)[global], character(0))
})

test_that("no hash in a PowerShell script has an if for a value", {
  # Windows PowerShell 5.1 refuses the whole script for one without an else.
  # PowerShell 7 reads it.
  files <- c(list.files("..", pattern = "\\.ps1$", full.names = TRUE),
             list.files("../../inst", pattern = "\\.ps1$", full.names = TRUE, recursive = TRUE))
  expect_gte(length(files), 2L)
  for (file in files) {
    expect_equal(grep("^\\s*[\"'A-Za-z_ ]+ = if\\b", readLines(file), value = TRUE), character(0),
                 info = file)
  }
})
