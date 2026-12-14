# What update.R and installers.R need of Windows. Each action writes JSON.
#
#   new-certificate <pfx> <name>  make a code signing certificate, whose
#                                 password is PFX_PASSWORD
#   signature <file>              who signed the file, and whether it is valid
#   program <exe>                 the version that the program states, if any
#   running <exe>                 the ids of the processes that run the program
#   msi <file>                    the properties of an msi, and its license
#   installed <name>              the app's entries in the list of installed apps
#   press <window> <button>       wait for a window with this title, and press
#                                 the button in it through UI Automation, as a
#                                 screen reader does
param(
  [Parameter(Mandatory = $true, Position = 0)][string]$Action,
  [Parameter(Mandatory = $true, Position = 1)][string]$First,
  [Parameter(Position = 2)][string]$Second,
  [int]$Wait = 60
)
# PowerShell 7 leaves its own modules on this path, and Windows PowerShell
# cannot load them. Almost every command is in a module, so this comes first.
$env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
$ErrorActionPreference = 'Stop'

function New-Certificate([string]$Pfx, [string]$Name) {
  $store = 'Cert:\CurrentUser\My'
  $made = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=$Name" `
    -CertStoreLocation $store -NotAfter (Get-Date).AddDays(2)
  try {
    $password = ConvertTo-SecureString $env:PFX_PASSWORD -AsPlainText -Force
    Export-PfxCertificate -Cert $made -FilePath $Pfx -Password $password | Out-Null
  } finally {
    Remove-Item -Path "$store\$($made.Thumbprint)" -DeleteKey
  }
  @{ thumbprint = $made.Thumbprint }
}

function Get-Signature([string]$File) {
  $found = Get-AuthenticodeSignature -LiteralPath $File
  @{
    status = "$($found.Status)"
    thumbprint = if ($found.SignerCertificate) { $found.SignerCertificate.Thumbprint }
    timestamp = if ($found.TimeStamperCertificate) { $found.TimeStamperCertificate.Subject }
  }
}

# The msi's objects have no type library, so each member is called by name.
function Invoke-Com($Object, [string]$Member, [string]$Kind, $Arguments) {
  $Object.GetType().InvokeMember($Member, $Kind, $null, $Object, $Arguments)
}

# The rows of a query, each as its texts joined by a tab.
function Read-MsiTable($Database, [string]$Query, [int]$Fields) {
  $view = Invoke-Com $Database 'OpenView' 'InvokeMethod' @($Query)
  Invoke-Com $view 'Execute' 'InvokeMethod' $null | Out-Null
  while ($record = Invoke-Com $view 'Fetch' 'InvokeMethod' $null) {
    $texts = foreach ($field in 1..$Fields) {
      Invoke-Com $record 'StringData' 'GetProperty' @($field)
    }
    $texts -join "`t"
  }
  Invoke-Com $view 'Close' 'InvokeMethod' $null | Out-Null
}

function Get-Msi([string]$File) {
  $installer = New-Object -ComObject WindowsInstaller.Installer
  $database = Invoke-Com $installer 'OpenDatabase' 'InvokeMethod' @($File, 0)
  $properties = @{}
  foreach ($row in Read-MsiTable $database 'SELECT `Property`, `Value` FROM `Property`' 2) {
    $name, $value = $row -split "`t", 2
    $properties[$name] = $value
  }
  $query = "SELECT ``Text`` FROM ``Control`` WHERE ``Type`` = 'ScrollableText'"
  $license = @(Read-MsiTable $database $query 1) -join "`n"
  @{ properties = $properties; license = $license }
}

function Get-InstalledApps([string]$Name) {
  $roots = 'HKCU:\Software', 'HKLM:\Software', 'HKLM:\Software\WOW6432Node'
  $found = @(foreach ($root in $roots) {
    $list = "$root\Microsoft\Windows\CurrentVersion\Uninstall"
    if (-not (Test-Path $list)) { continue }
    foreach ($key in Get-ChildItem $list) {
      if ("$($key.GetValue('DisplayName'))" -ne $Name) { continue }
      @{
        place = $root
        version = "$($key.GetValue('DisplayVersion'))"
        publisher = "$($key.GetValue('Publisher'))"
        folder = "$($key.GetValue('InstallLocation'))".Trim('"').TrimEnd('\')
      }
    }
  })
  @{ apps = $found }
}

# UI Automation's own search from the desktop leaves out a dialog that another
# window owns, so this lists the windows.
$windowList = @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class TopWindows {
  private delegate bool Callback(IntPtr window, IntPtr data);
  [DllImport("user32.dll")] private static extern bool EnumWindows(Callback callback, IntPtr data);
  [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  private static extern int GetWindowText(IntPtr window, StringBuilder text, int count);

  public static Dictionary<IntPtr, string> Titled() {
    var found = new Dictionary<IntPtr, string>();
    EnumWindows(delegate(IntPtr window, IntPtr data) {
      var title = new StringBuilder(512);
      GetWindowText(window, title, title.Capacity);
      if (IsWindowVisible(window) && title.Length > 0) found[window] = title.ToString();
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
'@

function Invoke-Button([string]$Window, [string]$Button) {
  Add-Type -AssemblyName UIAutomationClient
  Add-Type -AssemblyName UIAutomationTypes
  Add-Type -TypeDefinition $windowList
  $named = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::NameProperty, $Button)
  $deadline = (Get-Date).AddSeconds($Wait)
  $asked = $false
  $problem = ''
  do {
    $titles = [TopWindows]::Titled()
    if ($asked -and $titles.Values -notcontains $Window) { return @{ pressed = $true } }
    foreach ($handle in @($titles.Keys)) {
      if ($titles[$handle] -ne $Window) { continue }
      try {
        $dialog = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        $element = $dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $named)
        if (-not $element) { continue }
        $pattern = $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
        # A dialog that closes at once can make the call raise an error.
        $asked = $true
        $pattern.Invoke()
      } catch {
        $problem = " The last error: $($_.Exception.Message)"
      }
    }
    Start-Sleep -Milliseconds 500
  } while ((Get-Date) -lt $deadline)
  throw ("Could not press '$Button' in a window titled '$Window' within $Wait s. " +
    "The windows: $(@($titles.Values) -join '; ').$problem")
}

$answer = switch ($Action) {
  'new-certificate' { New-Certificate $First $Second }
  'signature' { Get-Signature $First }
  'program' {
    # An installer that is at work can have removed it for a moment.
    $file = Get-Item -LiteralPath $First -ErrorAction SilentlyContinue
    @{ version = if ($file) { $file.VersionInfo.ProductVersion } }
  }
  'running' {
    $ids = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq $First } |
        ForEach-Object { [int]$_.ProcessId })
    @{ ids = $ids }
  }
  'msi' { Get-Msi $First }
  'installed' { Get-InstalledApps $First }
  'press' { Invoke-Button $First $Second }
  default { throw "Unknown action: $Action" }
}
# The output goes through the console's code page, so only ASCII leaves here.
[regex]::Replace((ConvertTo-Json $answer -Depth 5 -Compress), '[^\x00-\x7f]',
  { param($found) '\u{0:x4}' -f [int][char]$found.Value })
