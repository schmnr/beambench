// CI only. Tauri invokes this for the desktop and for installer artifacts.
using System;
using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;

internal static class BundleSign {
    static string Required(string name) {
        string s = Environment.GetEnvironmentVariable(name);
        if (String.IsNullOrWhiteSpace(s) || s.Contains("\"")) throw new InvalidOperationException(name);
        return s;
    }
    static string Digest(string path) {
        using (var sha = SHA256.Create())
        using (var f = File.OpenRead(path))
            return BitConverter.ToString(sha.ComputeHash(f)).Replace("-", "");
    }
    static int Main(string[] args) {
        if (args.Length != 1 || args[0].Contains("\"")) return 2;
        string binary = Path.GetFullPath(args[0]);
        if (!File.Exists(binary)) return 3;
        bool staging = Environment.GetEnvironmentVariable("BB_STAGE_NSIS") == "1";
        if (String.Equals(Path.GetFileName(binary), "beambench-tauri.exe", StringComparison.OrdinalIgnoreCase)) {
            // Tauri restores its input on success. Save the exact marked PE while
            // it is available, then compare both digests on the final pass.
            string pinned = Required("BB_MARKED_DESKTOP");
            if (staging) {
                File.Copy(binary, pinned, false);
                return 0;
            }
            if (Digest(binary) != Required("BB_MARKED_HASH")) return 4;
            string expected = Required("BB_DISCOVERY_DESKTOP_HASH");
            if (Digest(pinned) != expected) return 5;
            File.Copy(pinned, binary, true);
            return Digest(binary) == expected ? 0 : 6;
        }
        if (staging) return 0;
        var cli = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            @".cargo\bin\artifact-signing-cli.exe");
        var cmd = new ProcessStartInfo(cli, String.Format(
            "-e \"{0}\" -a \"{1}\" -c \"{2}\" -d \"Beam Bench\" \"{3}\"",
            Required("WINDOWS_SIGNING_ENDPOINT"), Required("WINDOWS_SIGNING_ACCOUNT"),
            Required("WINDOWS_SIGNING_CERTIFICATE_PROFILE"), binary));
        cmd.UseShellExecute = false;
        using (var proc = Process.Start(cmd)) {
            proc.WaitForExit();
            return proc.ExitCode;
        }
    }
}
