# Find the interpreter in a bundled Python runtime

Looks where the wrapper looks, in the same order: for each folder E in
`runtime_dir`, by name, `E/python/bin/<exe>`, `E/python/bin/python`,
`E/python/<exe>`, `E/bin/<exe>`, `E/bin/python`, `E/<exe>` and
`E/install/bin/<exe>`; then `runtime_dir/bin/<exe>`. `<exe>` is
`python.exe` on Windows and `python3` elsewhere.

## Usage

``` r
find_bundled_python(runtime_dir)
```

## Arguments

- runtime_dir:

  Character. The `resources/runtime/Python` folder.

## Value

The interpreter's path, or `NULL` when there is none.
