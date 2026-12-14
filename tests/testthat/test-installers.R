# The installers a build makes, and the settings they follow.

test_that("one_click: true and a fixed install folder warn that they do nothing", {
  check <- function(...) validate_config(list(installer = list(...)))
  expect_null(default_config()$installer$one_click)
  expect_warning(check(one_click = TRUE), class = "shinytauri_installer_key_ignored")
  expect_warning(check(allow_to_change_installation_directory = FALSE),
                 class = "shinytauri_installer_key_ignored")
  expect_no_warning(check(one_click = FALSE, allow_to_change_installation_directory = TRUE))
  # The directory page does not depend on one_click.
  expect_no_error(check(allow_to_change_installation_directory = TRUE))
})
