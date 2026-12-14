# Find the clang that a Windows ARM64 build would use

ring builds its C code for Windows on ARM64 with clang. The cc crate
takes the compiler from the first of `CC_aarch64-pc-windows-msvc`,
`CC_aarch64_pc_windows_msvc`, `HOST_CC` (on an ARM64 machine) or
`TARGET_CC` (on an x64 one, which cross-compiles) and `CC` that is set.
ring keeps that compiler when it is a clang, and otherwise runs `clang`
from PATH. `clang-cl` is not a clang here.

## Usage

``` r
find_arm64_clang(host_arch = detect_current_arch())
```

## Arguments

- host_arch:

  Character string. The architecture of this machine, `"x64"` or
  `"arm64"`.

## Value

Character string. The clang on PATH, or the value of the variable that
names a clang. `NULL` when there is none.
