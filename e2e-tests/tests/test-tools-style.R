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
