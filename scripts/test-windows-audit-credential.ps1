#Requires -Version 7.2

function Initialize-CodeyardAuditCredentialFixture {
    if ('Codeyard.Tests.AuditCredential' -as [type]) { return }
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;

namespace Codeyard.Tests {
    public static class AuditCredential {
        private const uint Generic = 1;
        private const uint Session = 1;
        private const uint LocalMachine = 2;
        private const int NotFound = 1168;
        private static readonly object Gate = new object();
        private static readonly Dictionary<string, OwnedCredential> Owned =
            new Dictionary<string, OwnedCredential>(StringComparer.Ordinal);

        private sealed class OwnedCredential {
            public readonly string Account;
            public readonly byte[] Token;
            public OwnedCredential(string account, byte[] token) {
                Account = account;
                Token = token;
            }
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct Credential {
            public uint Flags, Type;
            public IntPtr TargetName, Comment;
            public FILETIME LastWritten;
            public uint CredentialBlobSize;
            public IntPtr CredentialBlob;
            public uint Persist, AttributeCount;
            public IntPtr Attributes, TargetAlias, UserName;
        }

        [DllImport("advapi32.dll", ExactSpelling = true, SetLastError = true, CharSet = CharSet.Unicode)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CredReadW(string target, uint type, uint flags, out IntPtr credential);

        [DllImport("advapi32.dll", ExactSpelling = true, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CredWriteW(ref Credential credential, uint flags);

        [DllImport("advapi32.dll", ExactSpelling = true, SetLastError = true, CharSet = CharSet.Unicode)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CredDeleteW(string target, uint type, uint flags);

        [DllImport("advapi32.dll", ExactSpelling = true)]
        private static extern void CredFree(IntPtr credential);

        private enum State { Missing, Exact, Occupied }

        private static State Read(string target, string account, byte[] expected) {
            if (!CredReadW(target, Generic, 0, out IntPtr result)) {
                int error = Marshal.GetLastWin32Error();
                if (error == NotFound) { return State.Missing; }
                throw new Win32Exception(error);
            }
            if (result == IntPtr.Zero) { throw new InvalidOperationException("Missing credential record."); }
            try {
                Credential record = Marshal.PtrToStructure<Credential>(result);
                if (!String.Equals(Marshal.PtrToStringUni(record.TargetName), target, StringComparison.Ordinal) ||
                    !String.Equals(Marshal.PtrToStringUni(record.UserName), account, StringComparison.Ordinal)) {
                    return State.Occupied;
                }
                if (expected == null) { return State.Exact; }
                if (record.CredentialBlob == IntPtr.Zero || record.CredentialBlobSize != expected.Length) {
                    return State.Occupied;
                }
                int difference = 0;
                for (int index = 0; index < expected.Length; ++index) {
                    difference |= Marshal.ReadByte(record.CredentialBlob, index) ^ expected[index];
                }
                return difference == 0 ? State.Exact : State.Occupied;
            } finally {
                CredFree(result);
            }
        }

        private static void Write(string target, string account, byte[] bytes, uint persistence) {
            var credential = new Credential { Type = Generic, Persist = persistence, CredentialBlobSize = (uint)bytes.Length };
            GCHandle pin = default;
            try {
                credential.TargetName = Marshal.StringToHGlobalUni(target);
                credential.UserName = Marshal.StringToHGlobalUni(account);
                pin = GCHandle.Alloc(bytes, GCHandleType.Pinned);
                credential.CredentialBlob = pin.AddrOfPinnedObject();
                if (!CredWriteW(ref credential, 0)) { throw new Win32Exception(Marshal.GetLastWin32Error()); }
            } finally {
                if (pin.IsAllocated) { pin.Free(); }
                Marshal.FreeHGlobal(credential.UserName);
                Marshal.FreeHGlobal(credential.TargetName);
            }
        }

        private static bool IsHex(string value, int length) {
            if (value == null || value.Length != length) { return false; }
            foreach (char digit in value) {
                if (!(digit >= '0' && digit <= '9') && !(digit >= 'a' && digit <= 'f')) { return false; }
            }
            return true;
        }

        public static string Run(string action, string reference, string account, string token) {
            if (!IsHex(reference, 32) || !IsHex(account, 32)) { throw new ArgumentException("Invalid fixture identity."); }
            return RunOwned(action, "zed:url=codeyard-database-audit-delivery-v1:" + reference, account, token, 64, LocalMachine);
        }

        public static string RunPostgresProfile(string action, string key, string password) {
            const string prefix = "codeyard-native-postgres@";
            if (key == null || !key.StartsWith(prefix, StringComparison.Ordinal) || key.Length != prefix.Length + 49 ||
                key[prefix.Length + 16] != ':' || !IsHex(key.Substring(prefix.Length, 16), 16) ||
                !IsHex(key.Substring(prefix.Length + 17), 32)) {
                throw new ArgumentException("Invalid saved profile fixture identity.");
            }
            return RunOwned(action, "zed:url=" + key, "upgrade_reader", password, 48, Session);
        }

        private static string RunOwned(string action, string target, string account, string token, int tokenLength, uint persistence) {
            lock (Gate) {
                if (action == "Remove" && String.IsNullOrEmpty(token)) {
                    return Remove(target, account);
                }
                if (action != "Add" || !IsHex(token, tokenLength)) {
                    throw new ArgumentException("Invalid fixture action or token.");
                }
                if (Owned.ContainsKey(target) || Read(target, account, null) != State.Missing) {
                    throw new InvalidOperationException("The fixture target is already occupied.");
                }
                byte[] bytes = Encoding.ASCII.GetBytes(token);
                // Retain ownership if the write succeeds and verification fails.
                Owned.Add(target, new OwnedCredential(account, bytes));
                Write(target, account, bytes, persistence);
                if (Read(target, account, bytes) != State.Exact) {
                    throw new InvalidOperationException("The fixture credential did not persist as written.");
                }
                return "added";
            }
        }

        private static string Remove(string target, string account) {
            if (!Owned.TryGetValue(target, out OwnedCredential owned)) {
                if (Read(target, account, null) == State.Missing) { return "missing"; }
                throw new InvalidOperationException("The worker does not own this credential.");
            }
            if (!String.Equals(owned.Account, account, StringComparison.Ordinal)) {
                throw new InvalidOperationException("The fixture account does not match.");
            }
            State current = Read(target, account, owned.Token);
            if (current == State.Occupied) {
                throw new InvalidOperationException("The fixture credential does not match the expected owner and token.");
            }
            if (current == State.Exact) {
                if (!CredDeleteW(target, Generic, 0)) {
                    int error = Marshal.GetLastWin32Error();
                    if (error != NotFound) { throw new Win32Exception(error); }
                }
                if (Read(target, account, null) != State.Missing) {
                    throw new InvalidOperationException("The fixture target remained occupied after cleanup.");
                }
            }
            Owned.Remove(target);
            Array.Clear(owned.Token, 0, owned.Token.Length);
            return current == State.Missing ? "missing" : "removed";
        }

        public static int Clear() {
            lock (Gate) {
                int removed = 0;
                Exception failure = null;
                foreach (string target in new List<string>(Owned.Keys)) {
                    try {
                        if (Remove(target, Owned[target].Account) == "removed") { ++removed; }
                    } catch (Exception error) {
                        if (failure == null) { failure = error; }
                    }
                }
                if (failure != null) { throw new InvalidOperationException("Could not clean every owned fixture credential.", failure); }
                return removed;
            }
        }
    }
}
'@ -ErrorAction Stop
}

function Assert-CodeyardAuditCredentialFixtureScope {
    if (-not $IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'Run the audit credential fixture only as the user of a disposable GitHub-hosted Windows runner.'
    }
}

function Invoke-CodeyardAuditCredentialFixture {
    param(
        [Parameter(Mandatory)][string]$Action,
        [Parameter(Mandatory)][string]$Reference,
        [Parameter(Mandatory)][string]$Account,
        [string]$Token
    )

    Assert-CodeyardAuditCredentialFixtureScope
    Initialize-CodeyardAuditCredentialFixture
    [Codeyard.Tests.AuditCredential]::Run($Action, $Reference, $Account, $Token)
}

function Clear-CodeyardAuditCredentialFixture {
    Assert-CodeyardAuditCredentialFixtureScope
    Initialize-CodeyardAuditCredentialFixture
    [Codeyard.Tests.AuditCredential]::Clear()
}
