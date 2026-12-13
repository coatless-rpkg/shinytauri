test_that("compute_sha256 hashes a file's bytes", {
  path <- withr::local_tempfile()
  writeBin(charToRaw("abc"), path)
  expect_equal(compute_sha256(path),
               "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
})

test_that("compute_sha256 gives NA for a file that does not exist", {
  expect_identical(compute_sha256(file.path(withr::local_tempdir(), "missing")),
                   NA_character_)
})
