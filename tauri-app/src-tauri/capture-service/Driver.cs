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
    // Preserve the enrollment checks on every path, including retries after a reboot.
    internal static int Enable(Func<int> probe,Func<bool> prior,Action checkFiles,
        Func<int> install,Action remember,Func<int> enroll){
        int status=probe();
        bool restart=false;
        if(status==10){
            if(prior())return 13;
            checkFiles();
            int result=install();
            if(result!=0)return result;
            status=probe();
            // A successful package-manager exit alone does not prove installation.
            if(status==10)return 18;
            if(status!=12)return status;
            remember();
            restart=true;
        }
        if(status!=12)return status;
        int code=enroll();
        if(code!=0)return code;
        code=probe();
        return code==0&&restart?15:code;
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
