# Dot-source on Windows to verify every embedded PE signature against the release publisher.
function Assert-WindowsAuthenticode([string]$Path, [string]$ExpectedPublisher) {
    if ([string]::IsNullOrWhiteSpace($ExpectedPublisher) -or $ExpectedPublisher.Length -gt 4096 -or
        $ExpectedPublisher -cne $ExpectedPublisher.Trim() -or $ExpectedPublisher -match '\p{C}') {
        throw 'ExpectedPublisher must be the exact certificate subject distinguished name.'
    }
    try {
        [void][System.Security.Cryptography.X509Certificates.X500DistinguishedName]::new($ExpectedPublisher)
    } catch {
        throw 'ExpectedPublisher must be the exact certificate subject distinguished name.'
    }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item -isnot [System.IO.FileInfo] -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected a regular signed executable.'
    }
    $signature = Get-AuthenticodeSignature -LiteralPath $item.FullName
    if ($signature.Status -ne 'Valid' -or $signature.SignatureType -ne 'Authenticode' -or
        -not $signature.SignerCertificate -or -not $signature.TimeStamperCertificate -or
        -not [string]::Equals($signature.SignerCertificate.Subject, $ExpectedPublisher, [StringComparison]::Ordinal)) {
        throw "Invalid, untimestamped, or unexpected publisher signature on $($item.Name)."
    }

    if (-not ('Codeyard.Release.EmbeddedSignatures' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Security.Cryptography.X509Certificates;

namespace Codeyard.Release
{
    public static class EmbeddedSignatures
    {
        private const uint VerifySpecific = 1;
        private const uint GetSecondaryCount = 2;
        private const uint CloseState = 2;

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct FileInfo
        {
            public uint Size;
            [MarshalAs(UnmanagedType.LPWStr)]
            public string Path;
            public IntPtr File;
            public IntPtr KnownSubject;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct SignatureSettings
        {
            public uint Size, Index, Flags, SecondaryCount, VerifiedIndex;
            public IntPtr CryptoPolicy;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct TrustData
        {
            public uint Size;
            public IntPtr PolicyCallbackData, SipClientData;
            public uint UIChoice, RevocationChecks, UnionChoice;
            public IntPtr FileInfo;
            public uint StateAction;
            public IntPtr StateData, URLReference;
            public uint ProviderFlags, UIContext;
            public IntPtr SignatureSettings;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct ProviderSigner
        {
            public uint Size;
            public FILETIME VerifyAsOf;
            public uint CertChainCount;
            public IntPtr CertChain;
            public uint SignerType;
            public IntPtr SignerInfo;
            public uint Error, CounterSignerCount;
            public IntPtr CounterSigners, ChainContext;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct ProviderCertificate
        {
            public uint Size;
            public IntPtr CertificateContext;
        }

        [DllImport("wintrust.dll", ExactSpelling = true)]
        private static extern int WinVerifyTrust(IntPtr window, ref Guid action, ref TrustData data);

        [DllImport("wintrust.dll", ExactSpelling = true)]
        private static extern IntPtr WTHelperProvDataFromStateData(IntPtr state);

        [DllImport("wintrust.dll", ExactSpelling = true)]
        private static extern IntPtr WTHelperGetProvSignerFromChain(
            IntPtr provider, uint index, [MarshalAs(UnmanagedType.Bool)] bool counterSigner, uint counterIndex);

        [DllImport("wintrust.dll", ExactSpelling = true)]
        private static extern IntPtr WTHelperGetProvCertFromChain(IntPtr signer, uint index);

        public static bool Verify(string path, string publisher)
        {
            uint secondaryCount;
            if (!VerifyIndex(path, publisher, 0, VerifySpecific | GetSecondaryCount, out secondaryCount) ||
                secondaryCount > 31)
                return false;
            for (uint index = 1; index <= secondaryCount; index++)
            {
                uint unused;
                if (!VerifyIndex(path, publisher, index, VerifySpecific, out unused))
                    return false;
            }
            return true;
        }

        // Follow the Windows CodeSigning sample's per-index trust-state lifecycle.
        private static bool VerifyIndex(string path, string publisher, uint index, uint flags, out uint secondaryCount)
        {
            secondaryCount = 0;
            var action = new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");
            var info = new FileInfo { Size = (uint)Marshal.SizeOf<FileInfo>(), Path = path };
            var settings = new SignatureSettings {
                Size = (uint)Marshal.SizeOf<SignatureSettings>(),
                Index = index,
                Flags = flags,
                VerifiedIndex = uint.MaxValue
            };
            var data = new TrustData {
                Size = (uint)Marshal.SizeOf<TrustData>(),
                UIChoice = 2,           // WTD_UI_NONE
                RevocationChecks = 1,   // WTD_REVOKE_WHOLECHAIN
                UnionChoice = 1,        // WTD_CHOICE_FILE (embedded signature check)
                StateAction = 1,        // WTD_STATEACTION_VERIFY
                ProviderFlags = 0x80    // WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
            };
            data.FileInfo = Marshal.AllocHGlobal((int)info.Size);
            try
            {
                Marshal.StructureToPtr(info, data.FileInfo, false);
                try
                {
                    data.SignatureSettings = Marshal.AllocHGlobal((int)settings.Size);
                    Marshal.StructureToPtr(settings, data.SignatureSettings, false);
                    if (WinVerifyTrust(new IntPtr(-1), ref action, ref data) != 0)
                        return false;
                    settings = Marshal.PtrToStructure<SignatureSettings>(data.SignatureSettings);
                    secondaryCount = settings.SecondaryCount;
                    return settings.VerifiedIndex == index && VerifyPublisher(data.StateData, publisher);
                }
                finally
                {
                    if (data.StateData != IntPtr.Zero)
                    {
                        data.StateAction = CloseState;
                        WinVerifyTrust(new IntPtr(-1), ref action, ref data);
                    }
                    Marshal.FreeHGlobal(data.SignatureSettings);
                    Marshal.DestroyStructure<FileInfo>(data.FileInfo);
                }
            }
            finally
            {
                Marshal.FreeHGlobal(data.FileInfo);
            }
        }

        private static bool VerifyPublisher(IntPtr state, string publisher)
        {
            if (state == IntPtr.Zero)
                return false;
            var provider = WTHelperProvDataFromStateData(state);
            if (provider == IntPtr.Zero)
                return false;
            var signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
            if (signer == IntPtr.Zero || WTHelperGetProvSignerFromChain(provider, 1, false, 0) != IntPtr.Zero)
                return false;
            var data = Marshal.PtrToStructure<ProviderSigner>(signer);
            var certificate = Certificate(signer);
            if (data.Error != 0 || certificate == IntPtr.Zero ||
                data.CounterSignerCount == 0 || data.CounterSignerCount > 31)
                return false;

            // This constructor duplicates the borrowed CERT_CONTEXT. It also works in Windows PowerShell.
#pragma warning disable SYSLIB0057
            using (var leaf = new X509Certificate2(certificate))
#pragma warning restore SYSLIB0057
            {
                if (!String.Equals(leaf.Subject, publisher, StringComparison.Ordinal))
                    return false;
            }
            for (uint index = 0; index < data.CounterSignerCount; index++)
            {
                var timestamp = WTHelperGetProvSignerFromChain(provider, 0, true, index);
                if (timestamp == IntPtr.Zero || Marshal.PtrToStructure<ProviderSigner>(timestamp).Error != 0 ||
                    Certificate(timestamp) == IntPtr.Zero)
                    return false;
            }
            return true;
        }

        private static IntPtr Certificate(IntPtr signer)
        {
            var entry = WTHelperGetProvCertFromChain(signer, 0);
            return entry == IntPtr.Zero
                ? IntPtr.Zero
                : Marshal.PtrToStructure<ProviderCertificate>(entry).CertificateContext;
        }
    }
}
'@
    }
    if (-not [Codeyard.Release.EmbeddedSignatures]::Verify($item.FullName, $ExpectedPublisher)) {
        throw "An embedded signature on $($item.Name) failed publisher, timestamp, or Windows trust verification."
    }
}
