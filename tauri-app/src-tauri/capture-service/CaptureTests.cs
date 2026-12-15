using System;
using System.Reflection;
using System.IO;
class Test {
    static void Check(bool b){if(!b)throw new Exception("Test failure");}
    static void DriverChecks(){
        var never=new Func<int>(()=>{throw new Exception("Unexpected install or enrollment");});
        Action skip=()=>{};
        foreach(var status in new[]{0,11,13,14,15,19})
            Check(Driver.Enable(()=>status,()=>false,skip,never,skip,never)==status);
        Check(Driver.Enable(()=>10,()=>true,skip,never,skip,never)==13);
        foreach(var result in new[]{16,17,18})
            Check(Driver.Enable(()=>10,()=>false,skip,()=>result,skip,never)==result);
        Check(Driver.Enable(()=>10,()=>false,skip,()=>0,skip,never)==18);
        int state=10;
        Check(Driver.Enable(()=>state,()=>false,skip,()=>{state=11;return 0;},skip,never)==11);
        state=10;
        string steps="";
        int code=Driver.Enable(()=>state,()=>false,()=>steps+="V",
            ()=>{steps+="I";state=12;return 0;},()=>steps+="R",
            ()=>{steps+="E";state=0;return 0;});
        Check(code==15&&steps=="VIRE");
        state=12;
        Check(Driver.Enable(()=>state,()=>false,skip,never,skip,()=>16)==16);
        Check(Driver.Enable(()=>state,()=>false,skip,never,skip,()=>{state=0;return 0;})==0);
        Console.WriteLine("Discovery install, retry, restart, cancellation and version checks passed");
    }
    static void UpdateTests(){
        string root=Directory.CreateDirectory(Path.Combine(Path.GetTempPath(),Guid.NewGuid().ToString("N"))).FullName;
        string a=Path.Combine(root,"a"),b=Path.Combine(root,"b");
        var names=new[]{"a","b"};
        Action<int,string> stage=(i,path)=>File.WriteAllText(path,"new"+i);
        try{
            File.WriteAllText(a,"oldA");
            File.WriteAllText(b,"oldB");
            bool refused=false;
            using(var locked=File.Open(b,FileMode.Open,FileAccess.Read,FileShare.None)){
                try{EnrollmentFiles.Refresh(root,names,stage);}
                catch(IOException){refused=true;}
            }
            Check(refused&&File.ReadAllText(a)=="oldA"&&File.ReadAllText(b)=="oldB");
            EnrollmentFiles.Refresh(root,names,stage);
            Check(File.ReadAllText(a)=="new0"&&File.ReadAllText(b)=="new1");
            Check(Directory.GetFiles(root).Length==2);
            Console.WriteLine("Enrollment replacement and locked-file rollback passed");
        }finally{File.Delete(a);File.Delete(b);Directory.Delete(root,false);}
    }
    static void Main(string[] args){
        UpdateTests();
        DriverChecks();
        byte[] buf=new byte[24+16+28];
        buf[0]=212;buf[1]=195;buf[2]=178;buf[3]=161;buf[20]=249;
        buf[32]=28;buf[36]=28;buf[40]=27;buf[57]=1;buf[59]=7;buf[61]=2;buf[62]=3;buf[63]=1;
        int a=0,b=0;
        Check(Capture.Scan(buf,67,24,1,7,ref a,ref b)==24&&a==0);
        Check(Capture.Scan(buf,68,24,1,7,ref a,ref b)==68&&a==1);
        foreach(int index in new[]{0,20,32,36,40,57,59,63}){
            buf[index]^=1;
            bool rejected=false;
            try{Capture.Scan(buf,68,24,1,7,ref a,ref b);}catch(InvalidOperationException){rejected=true;}
            Check(rejected);
            buf[index]^=1;
        }
        Console.WriteLine("Packet bounds, foreign device, partial packet and malformed input checks passed");
        if(args.Length==3){
            using(var c=new Capture()){
                typeof(Capture).GetMethod("ValidateTarget",BindingFlags.Instance|BindingFlags.NonPublic).Invoke(c,new object[]{args[0],Int32.Parse(args[1]),Int32.Parse(args[2])});
                Console.WriteLine("Exact device instance and controller address verified");
            }
        }
    }
}