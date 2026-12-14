# Run codesign

Each signature needs an answer from Apple's timestamp server, and a
runtime has over a hundred, so a failure there is tried again.

## Usage

``` r
run_codesign(args, waits = c(2, 10), call = rlang::caller_env())
```

## Arguments

- args:

  Character vector. The arguments.

- waits:

  Numeric vector. The seconds to wait before each new try.

- call:

  Environment. The call to name in the error.

## Value

`NULL`, invisibly. Stops with class `shinytauri_signing_failed`.
