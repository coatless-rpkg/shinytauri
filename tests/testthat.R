library(testthat)
library(shinytauri)

# The tests use these two throughout. Both are only suggested.
if (requireNamespace("mockery", quietly = TRUE) && requireNamespace("withr", quietly = TRUE)) {
  test_check("shinytauri")
} else {
  message("Tests not run: they need the mockery and withr packages.")
}
