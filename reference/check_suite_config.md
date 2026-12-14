# Check a suite's apps list for [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)

Reports what
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
stops on before it builds any app of a suite: a list of one app, an id
or name that
[`check_suite_app_ids()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_suite_app_ids.md)
refuses, an entry without an `id`, `name` or `path`, two entries with
one id, and native apps of one language with different runtime
strategies.

## Usage

``` r
check_suite_config(config, verbose)
```

## Arguments

- config:

  List. The suite configuration, with its paths resolved.

- verbose:

  Logical. Whether to print the result.

## Value

A list of the `errors`, `warnings` and `info` found.

## Details

The ids and names are checked first, as
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
checks them. When they fail, that error stands for the entries and
[`validate_suite_entries()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_suite_entries.md)
is not run, so one problem gives one message.
