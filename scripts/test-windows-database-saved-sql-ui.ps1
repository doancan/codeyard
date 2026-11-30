# Drive the installed Codeyard UI on an isolated, interactive Windows desktop.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('prepare', 'verify')][string]$Phase,
    [Parameter(Mandatory)][ValidateRange(1, 2147483647)][int]$ProcessId,
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][string]$Other
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or -not [Environment]::UserInteractive) {
    throw 'Saved SQL acceptance requires an interactive Windows desktop.'
}
if ([Threading.Thread]::CurrentThread.GetApartmentState() -ne [Threading.ApartmentState]::MTA) {
    throw 'Launch the Saved SQL UI adapter in an MTA PowerShell process.'
}
foreach ($file in @($Source, $Other)) {
    if ($file -notmatch '^[A-Za-z]:[\\/]' -or -not [IO.File]::Exists($file)) {
        throw 'Provide absolute paths to the disposable SQLite fixtures.'
    }
}
if ([IO.Path]::GetFullPath($Source).Equals([IO.Path]::GetFullPath($Other), [StringComparison]::OrdinalIgnoreCase) -or
    [IO.Path]::GetFileName($Source).Equals([IO.Path]::GetFileName($Other), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Use visibly distinct source and isolation databases.'
}

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class CodeyardSavedSqlInput {
    [StructLayout(LayoutKind.Sequential)]
    private struct Keyboard {
        public ushort VirtualKey, Scan;
        public uint Flags, Time;
        public UIntPtr ExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Mouse {
        public int X, Y;
        public uint Data, Flags, Time;
        public UIntPtr ExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct InputValue {
        [FieldOffset(0)] public Keyboard Keyboard;
        [FieldOffset(0)] public Mouse Mouse;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Input {
        public uint Type;
        public InputValue Value;
    }

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern uint SendInput(uint count, Input[] inputs, int inputBytes);

    private static Input Key(ushort virtualKey, ushort scan, uint flags) {
        return new Input { Type = 1, Value = new InputValue {
            Keyboard = new Keyboard { VirtualKey = virtualKey, Scan = scan, Flags = flags }
        } };
    }

    private static void Send(IntPtr expectedWindow, uint expectedProcess, Input[] inputs) {
        uint owner;
        if (expectedWindow == IntPtr.Zero || GetForegroundWindow() != expectedWindow ||
            GetWindowThreadProcessId(expectedWindow, out owner) == 0 || owner != expectedProcess) {
            throw new InvalidOperationException("Refusing keyboard input outside the fixture window.");
        }
        if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(Input))) != inputs.Length) {
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Windows did not send the complete fixture input.");
        }
    }

    public static void ReplaceText(IntPtr window, uint process, string text) {
        var inputs = new Input[4 + text.Length * 2];
        // Ctrl+A, then Unicode text via VK_PACKET. No system clipboard.
        inputs[0] = Key(0x11, 0, 0);
        inputs[1] = Key(0x41, 0, 0);
        inputs[2] = Key(0x41, 0, 2);
        inputs[3] = Key(0x11, 0, 2);
        for (int index = 0; index < text.Length; index++) {
            inputs[4 + index * 2] = Key(0, text[index], 4);
            inputs[5 + index * 2] = Key(0, text[index], 6);
        }
        Send(window, process, inputs);
    }

    public static void Enter(IntPtr window, uint process) {
        Send(window, process, new[] { Key(0x0d, 0, 0), Key(0x0d, 0, 2) });
    }
}
'@

$ownedProcess = Get-Process -Id $ProcessId
if ($ownedProcess.ProcessName -ine 'codeyard' -or $ownedProcess.SessionId -eq 0 -or $ownedProcess.SessionId -ne (Get-Process -Id $PID).SessionId) {
    throw 'Use the installed fixture process in this desktop session.'
}
$controlType = [Windows.Automation.ControlType]
$automation = [Windows.Automation.AutomationElement]
$descendants = [Windows.Automation.TreeScope]::Descendants
$ellipsis = [char]0x2026
$dot = [char]0x00b7
$savedName = 'Upgrade fixture'
$sql = 'SELECT value AS result FROM evidence'
$unsaved = 'SELECT 999 AS unsaved'

function Wait-For([string]$Description, [scriptblock]$Probe) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 15) {
        if ($ownedProcess.HasExited) { throw 'The fixture process closed during desktop verification.' }
        try {
            $result = & $Probe
            if ($result) { return $result }
        }
        catch [Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting for $Description."
}

function Get-OwnedForeground {
    $handle = [CodeyardSavedSqlInput]::GetForegroundWindow()
    [uint32]$owner = 0
    if ($handle -ne [IntPtr]::Zero -and
        [CodeyardSavedSqlInput]::GetWindowThreadProcessId($handle, [ref]$owner) -ne 0 -and $owner -eq $ProcessId) {
        return $handle
    }
}

function Find-Control($Parent, [string]$Name, $Type) {
    $byName = [Windows.Automation.PropertyCondition]::new($automation::NameProperty, $Name)
    $byType = [Windows.Automation.PropertyCondition]::new($automation::ControlTypeProperty, $Type)
    $condition = [Windows.Automation.AndCondition]::new([Windows.Automation.Condition[]]@($byName, $byType))
    return $Parent.FindFirst($descendants, $condition)
}

function Read-Value($Element) {
    $pattern = $null
    if ($Element.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
        return $pattern.Current.Value
    }
}

function Wait-MainControl([string]$Name, $Type, [switch]$Enabled) {
    Wait-For $Name {
        $node = Find-Control ($automation::FromHandle($mainWindow)) $Name $Type
        if ($null -ne $node -and (-not $Enabled -or $node.Current.IsEnabled)) { return $node }
    }
}

function Invoke-Button($Node) {
    $pattern = $Node.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
}

function Open-Database([string]$Path) {
    $openLabel = "Open local SQLite$ellipsis"
    Invoke-Button (Wait-MainControl $openLabel $controlType::Button -Enabled)
    $dialog = Wait-For 'the owned Windows file dialog' {
        $handle = Get-OwnedForeground
        if ($handle -and $handle -ne $mainWindow) {
            $element = $automation::FromHandle($handle)
            if ($element.Current.ClassName -eq '#32770') { return $element }
        }
    }
    $fileName = Wait-For 'the native file name edit' {
        foreach ($label in @('File name:', 'File name')) {
            $node = Find-Control $dialog $label $controlType::Edit
            if ($null -ne $node) { return $node }
        }
        $edit = [Windows.Automation.PropertyCondition]::new($automation::ControlTypeProperty, $controlType::Edit)
        foreach ($id in @('1148', 'FileNameControlHost')) {
            $byId = [Windows.Automation.PropertyCondition]::new($automation::AutomationIdProperty, $id)
            $node = $dialog.FindFirst($descendants, $byId)
            if ($null -eq $node) { continue }
            if ($node.Current.ControlType -eq $controlType::Edit) { return $node }
            $field = $node.FindFirst($descendants, $edit)
            if ($null -ne $field) { return $field }
        }
    }
    $pattern = $fileName.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    $pattern.SetValue($Path)
    if ((Read-Value $fileName) -cne $Path) { throw 'The file dialog did not retain the requested fixture path.' }
    Invoke-Button (Wait-For 'the owned SQLite file confirmation' {
        foreach ($label in @($openLabel, 'Open')) {
            $node = Find-Control $dialog $label $controlType::Button
            if ($null -ne $node -and $node.Current.IsEnabled) { return $node }
        }
    })
    $prefix = [IO.Path]::GetFileName($Path) + " $dot SQLite $dot "
    $null = Wait-For 'the requested SQLite connection' {
        $condition = [Windows.Automation.PropertyCondition]::new($automation::ControlTypeProperty, $controlType::Text)
        foreach ($node in $automation::FromHandle($mainWindow).FindAll($descendants, $condition)) {
            if ($node.Current.Name.StartsWith($prefix, [StringComparison]::Ordinal)) { return $true }
        }
    }
}

function Open-PickerRow([string]$Title, [string]$Name) {
    $dialog = Wait-MainControl $Title $controlType::Window
    $row = Wait-For $Name { Find-Control $dialog $Name $controlType::ListItem }
    # SelectionItem.Select cannot accept an already-selected row. The AccessKit
    # focus action changes the selected row without submitting it.
    $row.SetFocus()
    $null = Wait-For "selection of $Name" {
        $node = Find-Control $dialog $Name $controlType::ListItem
        if ($null -ne $node) {
            $selection = $node.GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern)
            return $selection.Current.IsSelected
        }
    }
    Confirm-PickerFocus $Title
    [CodeyardSavedSqlInput]::Enter($mainWindow, $ProcessId)
}

function Confirm-PickerFocus([string]$Title) {
    $null = Wait-For "keyboard focus in $Title" {
        $node = $automation::FocusedElement
        $walker = [Windows.Automation.TreeWalker]::RawViewWalker
        while ($null -ne $node -and $node.Current.ProcessId -eq $ProcessId) {
            if ($node.Current.Name -ceq $Title -and $node.Current.ControlType -eq $controlType::Window) { return $true }
            $node = $walker.GetParent($node)
        }
    }
}

function Wait-Value([string]$Name, $Type, [string]$Expected) {
    $null = Wait-For "the expected value for $Name" {
        $node = Find-Control ($automation::FromHandle($mainWindow)) $Name $Type
        return $null -ne $node -and (Read-Value $node) -ceq $Expected
    }
}

function Set-Draft([string]$Value) {
    $field = Wait-MainControl 'SQL statement' $controlType::Edit -Enabled
    $field.SetFocus()
    $null = Wait-For 'SQL editor keyboard focus' {
        $focus = $automation::FocusedElement
        return $null -ne $focus -and $focus.Current.ProcessId -eq $ProcessId -and
            $focus.Current.Name -ceq 'SQL statement' -and $focus.Current.ControlType -eq $controlType::Edit
    }
    [CodeyardSavedSqlInput]::ReplaceText($mainWindow, $ProcessId, $Value)
    Wait-Value 'SQL statement' $controlType::Edit $Value
}

$mainWindow = Wait-For 'the installed fixture window in the foreground' {
    $handle = Get-OwnedForeground
    if ($handle -and $null -ne (Find-Control ($automation::FromHandle($handle)) "Open local SQLite$ellipsis" $controlType::Button)) {
        return $handle
    }
}
Open-Database $Source
if ($Phase -eq 'prepare') {
    if ($null -eq (Find-Control ($automation::FromHandle($mainWindow)) 'SQL statement' $controlType::Edit)) {
        Invoke-Button (Wait-MainControl 'New SQL tab' $controlType::Button -Enabled)
    }
    Set-Draft $sql
    Invoke-Button (Wait-MainControl "Saved queries$ellipsis" $controlType::Button -Enabled)
    Open-PickerRow 'Saved queries' "Save SQL draft$ellipsis"
    $field = Wait-MainControl 'Name saved query' $controlType::ComboBox -Enabled
    $field.SetFocus()
    Confirm-PickerFocus 'Name saved query'
    [CodeyardSavedSqlInput]::ReplaceText($mainWindow, $ProcessId, $savedName)
    Wait-Value 'Name saved query' $controlType::ComboBox $savedName
    Confirm-PickerFocus 'Name saved query'
    [CodeyardSavedSqlInput]::Enter($mainWindow, $ProcessId)
    $null = Wait-MainControl 'Saved SQL query.' $controlType::StatusBar
    Set-Draft $unsaved
    'Saved SQL predecessor verified.'
} else {
    $editor = Find-Control ($automation::FromHandle($mainWindow)) 'SQL statement' $controlType::Edit
    if ($null -ne $editor -and (Read-Value $editor) -ceq $unsaved) { throw 'The unsaved draft appeared after upgrade.' }
    Invoke-Button (Wait-MainControl "Saved queries$ellipsis" $controlType::Button -Enabled)
    Open-PickerRow 'Saved queries' "Open saved query$ellipsis"
    Open-PickerRow 'Choose a saved query to open' $savedName
    Wait-Value 'SQL statement' $controlType::Edit $sql
    Invoke-Button (Wait-For 'the enabled SQL run action' {
        $window = $automation::FromHandle($mainWindow)
        foreach ($label in @('Run selection', 'Run statement')) {
            $node = Find-Control $window $label $controlType::Button
            if ($null -ne $node -and $node.Current.IsEnabled) { return $node }
        }
    })
    Wait-Value 'Row 1, result' $controlType::DataItem '47'
    Open-Database $Other
    Invoke-Button (Wait-MainControl "Saved queries$ellipsis" $controlType::Button -Enabled)
    $null = Wait-MainControl 'No saved queries for this database.' $controlType::StatusBar
    'Saved SQL candidate verified.'
}
