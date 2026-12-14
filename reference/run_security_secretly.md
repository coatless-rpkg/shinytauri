# Run one `security` command without showing its arguments

Any process can read the arguments of another, and these hold passwords.
`security -i` reads its commands from standard input instead.

## Usage

``` r
run_security_secretly(args)
```

## Arguments

- args:

  Character vector. The command and its arguments.

## Value

`list(status, stderr)`.
