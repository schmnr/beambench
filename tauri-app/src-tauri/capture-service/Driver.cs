using System;
using System.IO;
using System.Diagnostics;
using System.ComponentModel;

static class Driver {
    internal const string Package="--id desowin.USBPcap --exact --version 1.5.4.0 --source winget";
    // WinGet owns retrieval, integrity checks, vendor UI and elevation.
    // No shell, arbitrary paths, license acceptance, or reboot switches.
    [System.Runtime.InteropServices.DllImport("kernel32.dll")]
    static extern ulong GetTickCount64();
    static string Marker { get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"BeamBench","usb-driver-boot.txt"); } }
    static long Boot(){return DateTime.UtcNow.AddMilliseconds(-(double)GetTickCount64()).Ticks;}
    internal static void RememberInstall(){
        try{
            Directory.CreateDirectory(Path.GetDirectoryName(Marker));
            File.WriteAllText(Marker,Boot().ToString());
        }catch(IOException){}catch(UnauthorizedAccessException){}
    }
    internal static bool NeedsRestart(){
        try{
            long then;
            return File.Exists(Marker)&&long.TryParse(File.ReadAllText(Marker),out then)&&then>0&&
                Math.Abs(then-Boot())<TimeSpan.TicksPerSecond*5;
        }catch(IOException){return false;}catch(UnauthorizedAccessException){return false;}
    }
    internal static int Install(){
        string local=Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string manager=Path.Combine(local,@"Microsoft\WindowsApps\winget.exe");
        if(!File.Exists(manager))return 17;
        try{
            var start=new ProcessStartInfo(manager,"install "+Package+" --interactive --no-upgrade"){
                UseShellExecute=false,WorkingDirectory=Environment.SystemDirectory
            };
            using(var installer=Process.Start(start)){
                installer.WaitForExit();
                if(installer.ExitCode==0||installer.ExitCode==3010)return 0;
                return installer.ExitCode==1223||installer.ExitCode==unchecked((int)0x800704c7)?16:18;
            }
        }catch(Win32Exception e){return e.NativeErrorCode==1223?16:17;}
    }
}
