# Add the runtime's entitlements to a program's own

`get-task-allow`, which lets a debugger attach, is taken out, since the
notary service refuses it.

## Usage

``` r
merge_entitlements(own = NULL)
```

## Arguments

- own:

  Character. The property list that `codesign -d --entitlements` prints,
  possibly empty, or `NULL`.

## Value

Character. A property list with both. An entitlement that the program
has keeps its value.
