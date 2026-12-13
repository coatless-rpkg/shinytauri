# The Python demo's bundled check: a Tauri app keeps its runtime in
# resources/runtime, beside the app's folder; a suite keeps it two folders up.

test_that("the Python demo looks for a Tauri app's runtime first", {
  path <- system.file("demos", "demo-py-single", "app.py", package = "shinytauri")
  text <- paste(readLines(path), collapse = "\n")
  tauri <- regexpr('os.path.join(app_dir, "..", "runtime", "Python")', text, fixed = TRUE)
  suite <- regexpr('os.path.join(app_dir, "..", "..", "runtime", "Python")', text, fixed = TRUE)
  expect_gt(tauri, 0)
  expect_gt(suite, tauri)
})
