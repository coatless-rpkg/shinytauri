# Read a JSON file of a generated Tauri project

Read a JSON file of a generated Tauri project

## Usage

``` r
read_project_json(path)
```

## Arguments

- path:

  Character. The file's path.

## Value

`list(exists, valid, content)`. `valid` is `FALSE` when the file is
missing or does not parse, and `content` is then `NULL`.
