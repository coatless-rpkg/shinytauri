test_that("SHINYTAURI_DEFAULTS contains runtime strategy options", {
  expect_true("valid_runtime_strategies" %in% names(SHINYTAURI_DEFAULTS))
  expect_equal(
    SHINYTAURI_DEFAULTS$valid_runtime_strategies,
    c("shinylive", "bundled", "system", "auto-download", "container")
  )
})

test_that("SHINYTAURI_DEFAULTS contains container engine options", {
  expect_true("valid_container_engines" %in% names(SHINYTAURI_DEFAULTS))
  expect_equal(
    SHINYTAURI_DEFAULTS$valid_container_engines,
    c("docker", "podman")
  )
})

test_that("SHINYTAURI_DEFAULTS contains container defaults", {
  expect_true("container" %in% names(SHINYTAURI_DEFAULTS))
  expect_equal(SHINYTAURI_DEFAULTS$container$engine, "docker")
  expect_null(SHINYTAURI_DEFAULTS$container$image)
  expect_null(SHINYTAURI_DEFAULTS$container$tag)
  expect_true(SHINYTAURI_DEFAULTS$container$pull_on_start)
})

test_that("SHINYTAURI_DEFAULTS contains dependency defaults", {
  expect_true("dependencies" %in% names(SHINYTAURI_DEFAULTS))
  expect_true(SHINYTAURI_DEFAULTS$dependencies$auto_detect)
  expect_equal(
    SHINYTAURI_DEFAULTS$dependencies$r$repos,
    list("https://cloud.r-project.org")
  )
  expect_equal(
    SHINYTAURI_DEFAULTS$dependencies$python$index_urls,
    list("https://pypi.org/simple")
  )
})

test_that("SHINYTAURI_DEFAULTS contains logging defaults", {
  expect_true("logging" %in% names(SHINYTAURI_DEFAULTS))
  expect_null(SHINYTAURI_DEFAULTS$logging$log_dir)
  expect_equal(SHINYTAURI_DEFAULTS$logging$log_level, "info")
})
