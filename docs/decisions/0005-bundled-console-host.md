# 0005: Windows terminals run in a console host we ship

Status: accepted, 2026-12-28

## Context

A Windows terminal goes through a console host that draws the program's output into a buffer and writes that buffer to us as text.
The one in older Windows passes sequences it does not know, such as the marks of shell integration (OSC 133), on at once, ahead of
text it has not drawn yet. Measured on Windows Server 2022 (build 20348) with 150 commands each in Windows PowerShell 5.1 and
PowerShell 7: the mark where typing starts came before the prompt's own text every time, the one where output starts came before the
typed line in 149 of 150, and the one where the command ended could come before its output. Recent commands were therefore saved
with the prompt in front of them, or as the prompt alone. Windows Server 2025 (build 26100) keeps the order. Windows 10 was not
measured; its console host is older than Server 2022's.

## Decision

Ship Microsoft's current console host, `conpty.dll` and `OpenConsole.exe` (MIT, NuGet package `Microsoft.Windows.Console.ConPTY`),
beside `Codeyard.exe`. `portable-pty` already prefers a `conpty.dll` there. The package and both files are pinned by SHA-256 in
`scripts/windows-conpty.ps1`, downloaded when Codeyard is built and never committed. With it, the same 300 commands had no mark out of
place, and a command took no longer (78 ms against 79 to 97 ms).

## Alternatives

- **Short waits before each mark in the PowerShell script:** 20 ms waits also left no mark out of place, but every command took about
  80 ms longer, and a busy machine can take longer to draw than any fixed wait.
- **Repairing the order in the terminal:** the stream does not say where a mark belonged.
- **No marks on older Windows:** no recent commands, quick fixes or command dots there.

## Consequences

- About 1.2 MB more in the package, and a component whose updates we have to follow.
- Every Windows terminal, cmd included, now runs in the same console host whatever the Windows version.
- The files keep Microsoft's signature; ours covers only our own executables.
- Without the two files (a plain `cargo build`, an EXE copied elsewhere) terminals use the system's console host, as before.
