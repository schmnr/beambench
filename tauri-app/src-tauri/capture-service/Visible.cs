using System;
using System.Globalization;
using System.Diagnostics;
using System.Threading;
using System.Windows.Automation;
using System.Text.RegularExpressions;
using System.Collections.Generic;

class Visible {
    static string Parse(string name,string value){
        if(name.Length>100||value.Length>32)return null;
        var m=Regex.Match(name.Trim(),@"^(power|frequency|pulse(?: width| duration)?)\s*:?\s*[\[(]?(%|kHz|Hz|ns|[µμu]s)?[\])]?\s*:?$",RegexOptions.IgnoreCase|RegexOptions.CultureInvariant);
        var n=Regex.Match(value.Trim(),@"^(\d+(?:\.\d+)?)\s*(%|kHz|Hz|ns|[µμu]s)?$");
        if(!m.Success||!n.Success)return null;
        var key=m.Groups[1].Value.ToLowerInvariant().Split(' ')[0];
        var unit=n.Groups[2].Value;
        var label=m.Groups[2].Value;
        if(unit!=""&&label!=""&&unit!=label)return null;
        if(unit=="")unit=label;
        if(unit=="us"||unit=="μs")unit="µs";
        double v;
        if(!double.TryParse(n.Groups[1].Value,NumberStyles.AllowDecimalPoint,CultureInfo.InvariantCulture,out v)||v>1e9)return null;
        if((key=="power"&&unit=="%"&&v<=100)||(key=="frequency"&&(unit=="Hz"||unit=="kHz")&&v>0)||(key=="pulse"&&(unit=="ns"||unit=="µs")))
            return key+" "+unit+" "+n.Groups[1].Value;
        return null;
    }
    static void Sample(Process p){
        p.Refresh();
        if(p.MainWindowHandle==IntPtr.Zero)return;
        var root=AutomationElement.FromHandle(p.MainWindowHandle);
        if(root.Current.IsOffscreen||root.Current.ProcessId!=p.Id)return;
        var items=root.FindAll(TreeScope.Descendants,new AndCondition(
            new PropertyCondition(AutomationElement.ProcessIdProperty,p.Id),
            new PropertyCondition(AutomationElement.IsOffscreenProperty,false),
            new PropertyCondition(AutomationElement.IsPasswordProperty,false),
            new OrCondition(new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.Edit),
            new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.Spinner),
            new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.Slider),
            new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.ComboBox))));
        var values=new Dictionary<string,string>();
        if(items.Count>256)return;
        foreach(AutomationElement item in items){
            var name=item.Current.Name;
            if(!Regex.IsMatch(name,@"^(power|frequency|pulse)\b",RegexOptions.IgnoreCase))continue;
            object pattern;
            string raw;
            if(item.TryGetCurrentPattern(ValuePattern.Pattern,out pattern))raw=((ValuePattern)pattern).Current.Value;
            else if(item.TryGetCurrentPattern(RangeValuePattern.Pattern,out pattern))raw=((RangeValuePattern)pattern).Current.Value.ToString(CultureInfo.InvariantCulture);
            else continue;
            var result=Parse(name,raw);
            if(result==null)continue;
            var key=result.Split(' ')[0];
            values[key]=values.ContainsKey(key)&&values[key]!=result?null:result;
        }
        long us=(DateTime.UtcNow.Ticks-621355968000000000L)/10;
        foreach(var value in values.Values)if(value!=null)Console.WriteLine(us+" "+value);
    }
    [MTAThread]
    static int Main(string[] args){
        Console.OutputEncoding=new System.Text.UTF8Encoding(false);
        if(args.Length==1&&args[0]=="test")return Parse("Power (%)","30")=="power % 30"&&Parse("Frequency","10 kHz")=="frequency kHz 10"&&Parse("Pulse duration","20 ns")=="pulse ns 20"&&Parse("Power","30")==null&&Parse("Power %","110")==null&&Parse("Password","12")==null?0:1;
        int seconds;
        if(args.Length!=2||!int.TryParse(args[1],out seconds)||seconds<1||seconds>180)return 2;
        var timer=Stopwatch.StartNew();
        new Thread(()=>{Thread.Sleep(seconds*1000+1000);Environment.Exit(3);}){IsBackground=true}.Start();
        Process selected=null;
        foreach(var p in Process.GetProcessesByName(System.IO.Path.GetFileNameWithoutExtension(args[0]))){
            try{
                if(!String.Equals(p.MainModule.FileName,args[0],StringComparison.OrdinalIgnoreCase)||p.MainWindowHandle==IntPtr.Zero)continue;
                if(selected!=null)return 2;
                selected=p;
            }catch(System.ComponentModel.Win32Exception){}
        }
        if(selected==null)return 2;
        while(timer.ElapsedMilliseconds<seconds*1000&&!selected.HasExited){
            try{Sample(selected);}catch(ElementNotAvailableException){}catch(InvalidOperationException){}
            Thread.Sleep(350);
        }
        return 0;
    }
}
