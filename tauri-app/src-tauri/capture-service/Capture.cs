// .NET Framework 4.8 x64. A single SCM start creates exactly one bounded session.
using System;
using System.IO;
using System.IO.Pipes;
using System.Diagnostics;
using System.Management;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

sealed class Capture : ServiceBase {
    const string Root=@"C:\Program Files\BeamBench Capture\";
    const string Tool=@"C:\Program Files\USBPcap\USBPcapCMD.exe";
    const int Limit=2097152;
    volatile bool stopping;
    Thread worker;
    Process current;
    readonly object gate=new object();
    int stage=1;
    static IntPtr lifetimeJob;
    [DllImport("kernel32.dll")] static extern bool GetNamedPipeClientProcessId(SafePipeHandle p,out uint pid);
    [DllImport("kernel32.dll")] static extern IntPtr CreateJobObject(IntPtr sa,string name);
    [DllImport("kernel32.dll")] static extern bool SetInformationJobObject(IntPtr job,int cls,IntPtr buf,uint size);
    [DllImport("kernel32.dll")] static extern bool AssignProcessToJobObject(IntPtr job,IntPtr process);
    static void Require(bool ok){if(!ok)throw new InvalidOperationException();}
    static string Hash(string file){
        using(var sha=SHA256.Create())using(var f=File.OpenRead(file))
            return BitConverter.ToString(sha.ComputeHash(f)).Replace("-","");
    }
    static void Contain(){
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION on x64. The service is the only
        // owner of this non-inheritable job handle. Include all its children.
        Require(IntPtr.Size==8);
        lifetimeJob=CreateJobObject(IntPtr.Zero,null);
        Require(lifetimeJob!=IntPtr.Zero);
        byte[] info=new byte[144]; info[17]=0x20; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        IntPtr mem=Marshal.AllocHGlobal(info.Length);
        try{
            Marshal.Copy(info,0,mem,info.Length);
            Require(SetInformationJobObject(lifetimeJob,9,mem,(uint)info.Length));
            Require(AssignProcessToJobObject(lifetimeJob,Process.GetCurrentProcess().Handle));
        }finally{Marshal.FreeHGlobal(mem);}
    }
    public Capture(){ServiceName="BeamBenchCapture";AutoLog=false;CanStop=true;}
    static void Main(){ServiceBase.Run(new Capture());}
    protected override void OnStart(string[] args){
        Require(args.Length==4&&Regex.IsMatch(args[0],@"\A[a-f0-9]{32}\z"));
        int bus=int.Parse(args[1]),addr=int.Parse(args[2]),seconds=int.Parse(args[3]);
        Require(bus>0&&bus<=65535&&addr>0&&addr<=127&&((seconds>=1&&seconds<=30)||seconds==120));
        Contain();
        worker=new Thread(delegate(){
            try {RunOnce(args[0],bus,addr,seconds);}catch(Exception){}
            finally{KillChild();if(!stopping)Stop();}
        });
        worker.IsBackground=true;
        worker.Start();
        var timeout=new Thread(delegate(){Thread.Sleep((seconds+42)*1000);Environment.Exit(1);});
        timeout.IsBackground=true; timeout.Start();
    }
    protected override void OnStop(){stopping=true;KillChild();}
    void KillChild(){
        lock(gate){
            if(current!=null){
                try{if(!current.HasExited)current.Kill();current.WaitForExit(1500);}catch(Exception){}
                current=null;
            }
        }
    }
    Process StartTool(string arguments){
        var si=new ProcessStartInfo(Tool,arguments);
        si.UseShellExecute=false;
        si.CreateNoWindow=true;
        si.WorkingDirectory=Path.GetDirectoryName(Tool);
        si.RedirectStandardOutput=true;
        si.RedirectStandardInput=true;
        si.RedirectStandardError=true;
        lock(gate){
            Require(!stopping&&current==null);
            current=Process.Start(si);
            current.BeginErrorReadLine();
            return current;
        }
    }
    string Listing(string args){
        using(var p=StartTool(args)){
            try{
                var result=p.StandardOutput.ReadToEndAsync();
                Require(p.WaitForExit(4500)&&p.ExitCode==0&&result.Wait(1000));
                return result.Result;
            }finally{KillChild();}
        }
    }
    static string DeviceName(string instance){
        string name=null;
        int found=0;
        using(var search=new ManagementObjectSearcher("SELECT DeviceID,Name,CompatibleID,Status FROM Win32_PnPEntity WHERE Present=True"))
        using(var list=search.Get()){
            foreach(ManagementObject row in list){
                if(!String.Equals((string)row["DeviceID"],instance,StringComparison.OrdinalIgnoreCase))continue;
                Require((string)row["Status"]=="OK");
                var ids=(string[])row["CompatibleID"];
                Require(ids!=null&&Array.Exists(ids,s=>Regex.IsMatch(s,@"^USB\\Class_(02|07|0A|FF)(&|$)",RegexOptions.IgnoreCase)));
                name=(string)row["Name"];found++;
            }
            Require(found==1&&!String.IsNullOrEmpty(name)&&name.IndexOfAny("{}\r\n".ToCharArray())<0);
            int same=0;
            foreach(ManagementObject row in list)
                if(String.Equals((string)row["Name"],name,StringComparison.OrdinalIgnoreCase))same++;
            Require(same==1);
        }
        return name;
    }
    void ValidateTarget(string instance,int bus,int address){
        string name=DeviceName(instance);
        int matches=0;
        foreach(Match m in Regex.Matches(Listing("--extcap-interfaces"),@"(?m)^interface \{value=\\\\\.\\USBPcap(\d+)\}")){
            int hub=int.Parse(m.Groups[1].Value);
            string listing=Listing(@"--extcap-interface \\.\USBPcap"+hub+" --extcap-config");
            foreach(string row in listing.Split('\n')){
                Match r=Regex.Match(row,@"^value \{arg=99\}\{value=(\d+)\}");
                if(!r.Success)continue;
                int id=int.Parse(r.Groups[1].Value);
                if(!row.Contains("{display=["+id+"] "+name+"}{enabled=true}"))continue;
                Require(hub==bus&&id==address);
                matches++;
            }
        }
        Require(matches==1);
    }
    static void Header(BinaryWriter writer,int code,int a,int b,int n){
        writer.Write(code);writer.Write(a);writer.Write(b);writer.Write(n);writer.Flush();
    }
    internal static int Scan(byte[] buf,int used,int pos,int bus,int addr,ref int sent,ref int received){
        if(used<24)return pos;
        Require(BitConverter.ToUInt32(buf,0)==0xa1b2c3d4u&&BitConverter.ToUInt32(buf,20)==249);
        while(pos+16<=used){
            int size=BitConverter.ToInt32(buf,pos+8);
            Require(size>=27&&size<=Limit-16&&BitConverter.ToInt32(buf,pos+12)==size);
            int p=pos+16;
            if(p+size>used)break;
            int h=BitConverter.ToUInt16(buf,p);
            Require(h>=27&&h<=size&&BitConverter.ToUInt16(buf,p+17)==bus&&
                BitConverter.ToUInt16(buf,p+19)==addr&&BitConverter.ToInt32(buf,p+23)==size-h);
            if(buf[p+22]==3&&h<size){
                if(buf[p+21]>=128)received++;else sent++;
            }
            pos=p+size;
        }
        return pos;
    }
    void Record(NamedPipeServerStream pipe,BinaryWriter writer,string instance,int bus,int addr,int seconds){
        byte[] stop=new byte[1];
        var finish=pipe.ReadAsync(stop,0,1);
        int used=0,pos=24,sent=0,received=0;
        byte[] bytes=new byte[Limit];
        stage=5;
        using(var p=StartTool(@"-d \\.\USBPcap"+bus+" --devices "+addr+" -o -")){
            try{
                var stream=p.StandardOutput.BaseStream;
                var clock=Stopwatch.StartNew();
                long next=0;
                while(clock.ElapsedMilliseconds<seconds*1000L&&!stopping){
                    Require(used<Limit);
                    var read=stream.ReadAsync(bytes,used,Math.Min(16384,Limit-used));
                    while(!read.IsCompleted&&!finish.IsCompleted&&clock.ElapsedMilliseconds<seconds*1000L&&!stopping){
                        if(clock.ElapsedMilliseconds>=next){
                            Header(writer,1,sent,received,used);
                            next=clock.ElapsedMilliseconds+350;
                        }
                        Task.WaitAny(new Task[]{read,finish},80);
                    }
                    if(finish.IsCompleted){Require(finish.Result==1&&stop[0]==1);break;}
                    if(!read.IsCompleted)break;
                    Require(read.Result>0);
                    used+=read.Result;
                    stage=6;
                    pos=Scan(bytes,used,pos,bus,addr,ref sent,ref received);
                }
            }finally{KillChild();}
        }
        stage=7;
        Require(!stopping&&pos>24&&sent+received>0);
        stage=8;
        ValidateTarget(instance,bus,addr);
        stage=9;
        Header(writer,2,sent,received,pos);
        writer.Write(bytes,0,pos);
        writer.Flush();
        pipe.WaitForPipeDrain();
    }
    void RunOnce(string nonce,int bus,int addr,int seconds){
        var config=File.ReadAllLines(Root+"device.txt");
        Require(config.Length==4);
        var security=new PipeSecurity();
        security.SetAccessRuleProtection(true,false);
        security.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.NetworkSid,null),PipeAccessRights.FullControl,AccessControlType.Deny));
        security.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.LocalSystemSid,null),PipeAccessRights.FullControl,AccessControlType.Allow));
        security.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(config[0]),PipeAccessRights.ReadWrite|PipeAccessRights.Synchronize,AccessControlType.Allow));
        using(var pipe=new NamedPipeServerStream("BeamBenchCapture-"+nonce,PipeDirection.InOut,1,PipeTransmissionMode.Byte,PipeOptions.Asynchronous,65536,65536,security)){
            var wait=pipe.BeginWaitForConnection(null,null);
            if(!wait.AsyncWaitHandle.WaitOne(7000))return;
            pipe.EndWaitForConnection(wait);
            var writer=new BinaryWriter(pipe);
            try{
                uint id;
                Require(GetNamedPipeClientProcessId(pipe.SafePipeHandle,out id));
                using(var client=Process.GetProcessById((int)id)){
                    string image=client.MainModule.FileName;
                    Require(String.Equals(image,Root+"BeamBench-Discovery.exe",StringComparison.OrdinalIgnoreCase));
                    stage=2;
                    Require(Hash(image)==config[2]&&!client.HasExited);
                }
                stage=3;
                Require(Hash(Tool)==config[3]);
                stage=4;
                ValidateTarget(config[1],bus,addr);
                Record(pipe,writer,config[1],bus,addr,seconds);
            }catch(Exception){
                if(stage!=9){Header(writer,3,stage,0,0);pipe.WaitForPipeDrain();}
            }
        }
    }
}
