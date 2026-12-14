# The cached runtime a bundled build embeds

Installs portable R or python-build-standalone into the cache with
[`install_r_portable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_r_portable.md)
or
[`install_python_standalone()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_python_standalone.md),
which skip the archive when it is cached, and returns the folder. The
one place the build reaches the installers itself. Each installer
fetches the published checksum on every call, so a build fetches it
twice: here, and again in
[`embed_r_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_r_runtime.md)
or
[`embed_python_runtime()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/embed_python_runtime.md).

## Usage

``` r
cached_runtime_dir(language, version, platform, arch, verbose = TRUE)
```

## Arguments

- language:

  Character. `"r"` or `"python"`.

- version:

  Character. The runtime version.

- platform:

  Character. The target platform.

- arch:

  Character. The target architecture.

- verbose:

  Logical. Whether to show progress.

## Value

The path of the cached runtime.

## Details

R's `timeout` option is raised to at least an hour for the call and put
back afterwards. Its default of 60 seconds ends the download of a
runtime of about 100 MB on a link slower than about 1.7 MB/s. The
installers use the option as they find it, so the build raises it here.
