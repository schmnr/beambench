using System;
using System.IO;
using System.Collections.Generic;

// Replace only named files in the existing protected enrollment. Stage and
// verify every byte before committing. The caller checks the account, device,
// service state, and package. Keep backups if a rollback itself fails.
internal static class EnrollmentFiles {
    internal static void Refresh(string root,string[] names,Action<int,string> stage){
        var suffix=".bb-"+Guid.NewGuid().ToString("N");
        var pending=new List<string>();
        var backups=new List<string>();
        var undo=new Stack<Action>();
        bool committed=false;
        try{
            for(int i=0;i<names.Length;i++){
                var name=names[i];
                if(Path.GetFileName(name)!=name||name=="."||name=="..")throw new InvalidDataException();
                var dest=Path.Combine(root,name);
                if(File.Exists(dest)&&(File.GetAttributes(dest)&FileAttributes.ReparsePoint)!=0)throw new InvalidDataException();
                var next=dest+suffix;
                pending.Add(next);
                stage(i,next);
            }
            for(int i=0;i<names.Length;i++){
                var dest=Path.Combine(root,names[i]);
                if(File.Exists(dest)){
                    var backup=dest+suffix+".old";
                    File.Replace(pending[i],dest,backup);
                    backups.Add(backup);
                    undo.Push(()=>File.Replace(backup,dest,null));
                }else{
                    File.Move(pending[i],dest);
                    undo.Push(()=>File.Delete(dest));
                }
            }
            committed=true;
        }catch{
            while(undo.Count>0)undo.Pop()();
            throw;
        }finally{
            foreach(var path in pending)if(File.Exists(path))File.Delete(path);
            if(committed)foreach(var path in backups)File.Delete(path);
        }
    }
}
