# Name the entrypoint's hash in the Dockerfile

Appends `# shinytauri: entrypoint.sh sha256 <hash>` as the last line of
`<dockerfile_dir>/Dockerfile`, where `<hash>` is the SHA-256 of
`<dockerfile_dir>/entrypoint.sh` in lowercase hex. The wrapper labels
the image with the Dockerfile's hash, and the image holds a copy of
`entrypoint.sh`, so this line makes a changed entrypoint give a new
image. A comment adds no image layer. A Dockerfile that does not end
with a newline gets one before the line.

## Usage

``` r
write_entrypoint_hash(dockerfile_dir)
```

## Arguments

- dockerfile_dir:

  Character. The folder that holds `Dockerfile` and `entrypoint.sh`,
  such as `<project>/resources/dockerfiles`.

## Value

The line, invisibly.
