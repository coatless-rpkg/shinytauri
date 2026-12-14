# The User-Agent shinytauri sends to crates.io

crates.io answers R's default User-Agent with HTTP 403. It accepts a
User-Agent that names the client and says where to find it.

## Usage

``` r
crates_io_user_agent()
```

## Value

Character string,
`"shinytauri/<version> (https://github.com/coatless-rpkg/shinytauri)"`.
