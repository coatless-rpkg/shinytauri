# What update.R and installers.R need of Windows. Each action writes JSON.
#
#   new-certificate <pfx> <name>  make a code signing certificate, whose
#                                 password is PFX_PASSWORD
#   signature <file>              who signed the file, and whether it is valid
#   program <exe>                 the version that the program states, if any
#   running <exe>                 the ids of the processes that run the program
#   msi <file>                    the properties of an msi, and its license
#   installed <name> <publisher>  the app's entries in the list of installed
#                                 apps, and the folder that the registry
#                                 remembers for its next installer
#   forget <name> <publisher>     delete that folder from the registry
#   end-updates                   end the installers that an app's update started
#   state <name> <publisher>      what helps to explain a failure
#   press <window> <button>       wait for a window with this title, and press
#                                 the button in it through UI Automation, as a
#                                 screen reader does, or else with a click
param(
  [Parameter(Mandatory = $true, Position = 0)][string]$Action,
  [Parameter(Position = 1)][string]$First,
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
  # Without a certificate both are null.
  @{
    status = "$($found.Status)"
    thumbprint = $found.SignerCertificate.Thumbprint
    timestamp = $found.TimeStamperCertificate.Subject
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

function Get-InstalledApps([string]$Name, [string]$Publisher) {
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
  $answer = @{ apps = $found }
  $key = "HKCU:\Software\$Publisher\$Name"
  if (Test-Path $key) {
    # The setup writes the default value, and an msi reads both.
    $values = (Get-Item $key).GetValue(''), (Get-Item $key).GetValue('InstallDir')
    $remembered = @($values | Where-Object { $_ }) -join '; '
    if ($remembered) { $answer.remembered = $remembered }
  }
  $answer
}

function Remove-RememberedFolder([string]$Name, [string]$Publisher) {
  $key = "HKCU:\Software\$Publisher\$Name"
  if (Test-Path $key) { Remove-Item -Path $key -Recurse }
  @{ there = Test-Path $key }
}

# The updater puts the installer into a temporary folder of its own.
function Get-UpdateInstallers {
  Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*-updater-*-installer*' }
}

function Stop-UpdateInstallers {
  $ids = @(Get-UpdateInstallers | ForEach-Object { [int]$_.ProcessId })
  foreach ($id in $ids) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
  @{ ended = $ids }
}

# Each part is there although another one failed.
function Get-State([string]$Name, [string]$Publisher) {
  $parts = [ordered]@{
    'the open windows' = {
      Add-Type -TypeDefinition $windowList
      @([TopWindows]::Titled().Values)
    }
    # The setup starts the new version through it.
    'explorer.exe' = {
      $shell = @(Get-Process explorer -ErrorAction SilentlyContinue)
      if ($shell) { "runs in session $($shell.SessionId -join ', ')" } else { 'does not run' }
    }
    'the running processes' = {
      @(Get-CimInstance Win32_Process |
          Where-Object { "$($_.Name) $($_.CommandLine)" -match 'shinytauri|msiexec|-updater-' } |
          ForEach-Object { "$($_.ProcessId) in session $($_.SessionId): $($_.Name) $($_.CommandLine)" })
    }
    'the installed app' = {
      $found = Get-InstalledApps $Name $Publisher
      @($found.apps | ForEach-Object { "$($_.version) in $($_.folder), listed under $($_.place)" })
      "The folder in the registry: $($found.remembered)"
    }
    'the event log' = {
      $since = (Get-Date).AddMinutes(-10)
      $events = Get-WinEvent -ErrorAction SilentlyContinue -MaxEvents 40 -FilterHashtable @{
        LogName = 'Application'; StartTime = $since
        ProviderName = 'MsiInstaller', 'Application Error', 'Windows Error Reporting'
      }
      @($events | ForEach-Object { "$($_.TimeCreated.ToString('HH:mm:ss')) $($_.Message)" })
    }
  }
  $state = [ordered]@{}
  foreach ($part in $parts.Keys) {
    $state[$part] = try { @(& $parts[$part]) } catch { @("not known: $($_.Exception.Message)") }
  }
  $state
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
  [DllImport("user32.dll")]
  private static extern bool EnumChildWindows(IntPtr parent, Callback callback, IntPtr data);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  private static extern int GetClassName(IntPtr window, StringBuilder name, int count);
  [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr window);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  private static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);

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

  // Clicks the dialog's button with this text. False when it has none.
  public static bool Click(IntPtr dialog, string button) {
    const uint BM_CLICK = 0x00F5;
    var found = IntPtr.Zero;
    EnumChildWindows(dialog, delegate(IntPtr child, IntPtr data) {
      var name = new StringBuilder(64);
      var text = new StringBuilder(512);
      GetClassName(child, name, name.Capacity);
      GetWindowText(child, text, text.Capacity);
      if (name.ToString() != "Button" || text.ToString().Replace("&", "") != button) return true;
      found = child;
      return false;
    }, IntPtr.Zero);
    if (found == IntPtr.Zero) return false;
    // A button can ignore the click while its dialog is not the active window.
    SetForegroundWindow(dialog);
    return PostMessage(found, BM_CLICK, IntPtr.Zero, IntPtr.Zero);
  }
}
'@

# What UI Automation sees in a window, to explain a button that was not pressed.
function Get-Elements([IntPtr]$Handle) {
  try {
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($Handle)
    $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
      [System.Windows.Automation.Condition]::TrueCondition)
    @($all | Select-Object -First 40 | ForEach-Object {
        $patterns = @($_.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName }) -join ', '
        "$($_.Current.ControlType.ProgrammaticName) '$($_.Current.Name)' of class " +
          "'$($_.Current.ClassName)' [$patterns]"
      }) -join '; '
  } catch {
    "not known: $($_.Exception.Message)"
  }
}

function Invoke-Button([string]$Window, [string]$Button) {
  Add-Type -AssemblyName UIAutomationClient
  Add-Type -AssemblyName UIAutomationTypes
  Add-Type -TypeDefinition $windowList
  # A task dialog holds more than one element with the name of a button, and
  # not all of them can be pressed.
  $named = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::NameProperty, $Button)
  $invokable = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty, $true)
  $both = [System.Windows.Automation.Condition[]]@($named, $invokable)
  $pressable = [System.Windows.Automation.AndCondition]::new($both)
  $deadline = (Get-Date).AddSeconds($Wait)
  $asked = $false
  $problem = ''
  $seen = ''
  do {
    $titles = [TopWindows]::Titled()
    if ($asked -and $titles.Values -notcontains $Window) { return @{ pressed = $true } }
    foreach ($handle in @($titles.Keys)) {
      if ($titles[$handle] -ne $Window) { continue }
      try {
        $dialog = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        $element = $dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $pressable)
        if ($element) {
          $pattern = $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
          # A dialog that closes at once can make the call raise an error.
          $asked = $true
          $pattern.Invoke()
          continue
        }
      } catch {
        $problem = " The last error: $($_.Exception.Message)"
      }
      if ([TopWindows]::Click($handle, $Button)) { $asked = $true }
      elseif (-not $seen) { $seen = " In it: $(Get-Elements $handle)." }
    }
    Start-Sleep -Milliseconds 500
  } while ((Get-Date) -lt $deadline)
  throw ("Could not press '$Button' in a window titled '$Window' within $Wait s. " +
    "The windows: $(@($titles.Values) -join '; ').$seen$problem")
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
  'installed' { Get-InstalledApps $First $Second }
  'forget' { Remove-RememberedFolder $First $Second }
  'end-updates' { Stop-UpdateInstallers }
  'state' { Get-State $First $Second }
  'press' { Invoke-Button $First $Second }
  default { throw "Unknown action: $Action" }
}
# The output goes through the console's code page, so only ASCII leaves here.
[regex]::Replace((ConvertTo-Json $answer -Depth 5 -Compress), '[^\x00-\x7f]',
  { param($found) '\u{0:x4}' -f [int][char]$found.Value })
