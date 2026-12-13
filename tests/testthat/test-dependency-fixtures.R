# --- The dependency file the wrapper reads ---

test_that("the Bioconductor dependency fixture is what R writes", {
  committed <- wrapper_fixture("dependencies-bioc-per-user.json")
  skip_if(committed == "", "dependencies-bioc-per-user.json is not in the installed package")
  expect_identical(bioc_fixture_lines(), readLines(committed))
})
