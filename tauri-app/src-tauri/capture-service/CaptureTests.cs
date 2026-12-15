using System;
using System.Reflection;
using System.IO;
class Test {
    static void Check(bool b){if(!b)throw new Exception("Test failure");}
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