# The tools that make the Windows installers

Tauri makes the `.exe` installer with NSIS and an msi with WiX. It keeps
both in `%LOCALAPPDATA%\tauri`, downloading what is missing when a build
needs it. A `makensis.exe` in the folder that `NSIS_PATH` names, or else
on PATH, is used instead of the downloaded NSIS. WiX has no such choice,
and needs VBScript, which newer versions of Windows can leave out.

## Usage

``` r
windows_installer_tools()
```

## Value

A list: `makensis`, the path of the user's own NSIS compiler, or `NULL`;
`nsis` and `wix`, whether Tauri has downloaded each tool; and
`vbscript`, whether Windows has VBScript.
