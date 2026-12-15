#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <shellapi.h>
#include <evntrace.h>
#include <evntcons.h>
#include <objbase.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Devices.Bluetooth.h>
#include <winrt/Windows.Devices.Enumeration.h>
#include <map>
#include <iostream>
#include <thread>
#include <fcntl.h>
#include <io.h>
using namespace std;
struct Config { DWORD seconds, ip, port, com; };
struct Sample { DWORD ms, kind; uint64_t length; };
struct Result {
    DWORD count, inbound;
    uint64_t bytes;
    Sample samples[16];
    void add(DWORD ms,DWORD kind,uint64_t length) {
        if(count<16) samples[count]={ms,kind,length};
        count++; inbound+=(kind&128)!=0; bytes+=length;
    }
};
struct Shared { Config config; volatile LONG ready; Result result; };
void ready(){ cout<<"READY"<<endl; }
void emitResult(const Result& r,DWORD seconds){
    cout<<"{\"count\":"<<r.count<<",\"inbound\":"<<r.inbound<<",\"bytes\":"<<r.bytes
        <<",\"elapsed\":"<<seconds*1000<<",\"samples\":[";
    for(DWORD i=0;i<min(16ul,r.count);i++){
        auto s=r.samples[i];
        cout<<(i?",":"")<<"{\"ms\":"<<s.ms<<",\"endpoint\":"<<s.kind<<",\"length\":"<<s.length<<"}";
    }
    cout<<"]}"<<endl;
}
using Files=map<wstring,pair<ULONGLONG,ULONGLONG>>;
Files snapshot(const wstring& path){
    WIN32_FIND_DATAW d{};
    Files files;
    auto h=FindFirstFileW((path+L"\\*").c_str(),&d);
    if(h==INVALID_HANDLE_VALUE){
        if(GetLastError()==ERROR_FILE_NOT_FOUND) return {};
        throw 4;
    }
    int n=0;
    do{
        if(++n>1024){FindClose(h);throw 4;}
        if(!(d.dwFileAttributes&(FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)))
            files[d.cFileName]={ULONGLONG(d.nFileSizeHigh)<<32|d.nFileSizeLow,
                ULONGLONG(d.ftLastWriteTime.dwHighDateTime)<<32|d.ftLastWriteTime.dwLowDateTime};
    }while(FindNextFileW(h,&d));
    auto err=GetLastError(); FindClose(h);
    if(err!=ERROR_NO_MORE_FILES)throw 4;
    return files;
}
void folder(const wstring& path,DWORD duration,Result& r){
    if(path.size()<3 || path.substr(1,2)!=L":\\" || path.find_first_of(L"*?")!=wstring::npos ||
        (GetFileAttributesW(path.c_str())&FILE_ATTRIBUTE_REPARSE_POINT))throw 4;
    auto drive=GetDriveTypeW(path.substr(0,3).c_str());
    if(drive!=DRIVE_FIXED && drive!=DRIVE_REMOVABLE)throw 4;
    auto old=snapshot(path);
    auto start=GetTickCount64();ready();
    while(GetTickCount64()-start<duration){
        Sleep(150);
        auto now=snapshot(path);
        for(auto& [name,meta]:now)
            if(!old.contains(name)||old.at(name)!=meta)
                r.add(DWORD(GetTickCount64()-start),old.contains(name)?1:0,meta.first);
        old.swap(now);
    }
}
void bluetooth(const wstring& name,DWORD duration,Result& r){
    using namespace winrt::Windows::Devices::Enumeration;
    using namespace winrt::Windows::Devices::Bluetooth;
    winrt::init_apartment();
    auto kind=DeviceInformationKind::AssociationEndpoint;
    winrt::hstring key=L"System.Devices.Aep.IsConnected", id;
    auto props=winrt::single_threaded_vector<winrt::hstring>({key});
    for(auto selector:{BluetoothDevice::GetDeviceSelectorFromPairingState(true),
                        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)}){
        auto devices=DeviceInformation::FindAllAsync(selector,props,kind).get();
        for(auto d:devices)if(name==d.Name().c_str()){
            if(!id.empty()&&id!=d.Id())throw 5;
            id=d.Id();
        }
    }
    if(id.empty())throw 5;
    int last=-1; auto start=GetTickCount64();
    do{
        auto d=DeviceInformation::CreateFromIdAsync(id,props,kind).get();
        if(!d||!d.Properties().HasKey(key))throw 5;
        int connected=winrt::unbox_value<bool>(d.Properties().Lookup(key));
        if(connected!=last)r.add(DWORD(GetTickCount64()-start),connected,0);
        if(last<0)ready();
        last=connected; Sleep(400);
    }while(GetTickCount64()-start<duration);
}
constexpr GUID network={0x7dd42a49,0x5329,0x4832,{0x8d,0xfd,0x43,0xd9,0x79,0x15,0x3a,0x88}};
constexpr GUID serial={0xedd08927,0x9cc4,0x4e65,{0xb9,0x70,0xc2,0x56,0x0f,0xb5,0xc2,0x89}};

struct Observer {
    Config cfg;
    Result result{};
    wchar_t device[512]{};
    uint64_t object=0;
    LONGLONG begin=0;
    void event(EVENT_RECORD* e){
        auto& h=e->EventHeader;
        auto id=h.EventDescriptor.Id;
        auto v=h.EventDescriptor.Version;
        auto data=(BYTE*)e->UserData;
        auto n=e->UserDataLength;
        auto dt=h.TimeStamp.QuadPart-begin;
        if(dt<0||dt>cfg.seconds*10000000LL)return;
        DWORD ms=DWORD(dt/10000);
        if(!cfg.com){
            if(h.ProviderId!=network||v||n<20||(id!=10&&id!=11&&id!=42&&id!=43))return;
            struct Packet {DWORD pid,size,dst,src; USHORT dp,sp;} p;
            memcpy(&p,data,sizeof p);
            bool in=id==11||id==43;
            // Kernel-Network uses the remote endpoint in daddr/dport for TCP in both directions.
            if((id==43?p.src:p.dst)==cfg.ip && ntohs(id==43?p.sp:p.dp)==cfg.port)
                result.add(ms,(in?128:0)+(id>=42?1:0),p.size);
            return;
        }
        // x64 Kernel-File manifests v0/v1. Track only an open of the selected device.
        if(h.ProviderId!=serial || v>1 || !(h.Flags&EVENT_HEADER_FLAG_64_BIT_HEADER)||id<12||id>16)return;
        unsigned offset=(v?8:16)+(id>=15?8:0);
        if(n<offset+8)return;
        uint64_t obj;
        memcpy(&obj,data+offset,8);
        if(!obj)return;
        if(obj==object && id<=14)object=0;
        if(id==12){
            unsigned start=offset+8+(v?4:0)+12;
            auto bytes=(wcslen(device)+1)*2;
            if(n==start+bytes && !_wcsnicmp(device,(wchar_t*)(data+start),bytes/2))object=obj;
        }else if(id>=15 && obj==object){
            unsigned sizeOffset=offset+16+(v?4:0);
            DWORD size;
            if(n<sizeOffset+4)return;
            memcpy(&size,data+sizeOffset,4);
            result.add(ms,id==15?128:0,size);
        }
    }
};
bool local(DWORD ip){
    auto a=ntohl(ip);
    return a>>24==10||a>>24==127||a>>16==0xc0a8||a>>20==0xac1||a>>16==0xa9fe;
}
int worker(Shared* shared,wstring name){
    Observer o{shared->config};
    auto c=o.cfg;
    if(!c.seconds||c.seconds>12||c.com>4096)return 2;
    if(c.com){
        if(!QueryDosDeviceW((L"COM"+to_wstring(c.com)).c_str(),o.device,512))return 6;
    }else if(!local(c.ip)||!c.port||c.port>65535)return 2;
    struct {EVENT_TRACE_PROPERTIES p; wchar_t name[128];} props{};
    auto& p=props.p;
    p.Wnode.BufferSize=sizeof props;
    p.Wnode.Flags=WNODE_FLAG_TRACED_GUID;
    p.Wnode.ClientContext=1;
    p.LogFileMode=EVENT_TRACE_REAL_TIME_MODE;
    p.FlushTimer=1;
    p.LoggerNameOffset=sizeof p;
    TRACEHANDLE session=0;
    if(StartTraceW(&session,name.c_str(),&p))return 7;
    auto stop=[&]{return ControlTraceW(session,nullptr,&p,EVENT_TRACE_CONTROL_STOP);};
    EVENT_TRACE_LOGFILEW log{};
    log.LoggerName=name.data();
    log.ProcessTraceMode=PROCESS_TRACE_MODE_REAL_TIME|PROCESS_TRACE_MODE_EVENT_RECORD;
    log.Context=&o;
    log.EventRecordCallback=[](EVENT_RECORD* e){static_cast<Observer*>(e->UserContext)->event(e);};
    auto handle=OpenTraceW(&log);
    if(handle==INVALID_PROCESSTRACE_HANDLE){stop();return 7;}
    if(EnableTraceEx2(session,c.com?&serial:&network,EVENT_CONTROL_CODE_ENABLE_PROVIDER,
        TRACE_LEVEL_VERBOSE,c.com?0x3a0:0x10,0,0,nullptr)){
        stop();CloseTrace(handle);return 7;
    }
    FILETIME ft;GetSystemTimePreciseAsFileTime(&ft);memcpy(&o.begin,&ft,8);
    ULONG status=1;
    thread reader;
    try{reader=thread([&]{status=ProcessTrace(&handle,1,nullptr,nullptr);});}
    catch(...){stop();CloseTrace(handle);return 7;}
    InterlockedExchange(&shared->ready,1);
    Sleep(c.seconds*1000);
    auto error=stop();
    if(error)CloseTrace(handle);
    reader.join();
    if(!error)CloseTrace(handle);
    if(error||status||p.EventsLost||p.RealTimeBuffersLost)return 7;
    shared->result=o.result;
    return 0;
}
int wmain(int argc,wchar_t** argv)try{
    GUID guid{};
    bool child=argc==3 && wstring(argv[1])==L"--worker";
    if(child){
        if(wcslen(argv[2])!=38||FAILED(CLSIDFromString(argv[2],&guid)))return 2;
    }else if(FAILED(CoCreateGuid(&guid)))return 2;
    wchar_t token[40]{};
    StringFromGUID2(guid,token,40);
    auto name=wstring(L"Local\\BeamBench")+token;
    if(child){
        auto h=OpenFileMappingW(FILE_MAP_WRITE,FALSE,name.c_str());
        auto s=(Shared*)MapViewOfFile(h,FILE_MAP_WRITE,0,0,sizeof(Shared));
        return s?worker(s,wstring(L"BeamBench")+token):7;
    }
    if(argc!=3)return 2;
    Config cfg{};
    wchar_t* end=nullptr;
    cfg.seconds=wcstoul(argv[2],&end,10);
    if(*end||!cfg.seconds||cfg.seconds>12)return 2;
    _setmode(_fileno(stdin),_O_U8TEXT);
    wstring target,mode=argv[1];getline(wcin,target);
    if(target.empty()||target.size()>1024)return 2;
    Result r{};
    if(mode==L"file")folder(target,cfg.seconds*1000,r);
    else if(mode==L"bluetooth")bluetooth(target,cfg.seconds*1000,r);
    else {
        if(mode==L"network"){
            auto i=target.find(L':');
            if(i==wstring::npos||InetPtonW(AF_INET,target.substr(0,i).c_str(),&cfg.ip)!=1||!local(cfg.ip))return 2;
            cfg.port=wcstoul(target.c_str()+i+1,&end,10);
            if(*end||!cfg.port||cfg.port>65535)return 2;
        }else if(mode==L"serial"&& !_wcsnicmp(target.c_str(),L"COM",3)){
            cfg.com=wcstoul(target.c_str()+3,&end,10);
            wchar_t device[512];
            if(*end||!cfg.com||cfg.com>4096||!QueryDosDeviceW((L"COM"+to_wstring(cfg.com)).c_str(),device,512))return 6;
        }else return 2;
        auto h=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Shared),name.c_str());
        if(!h||GetLastError()==ERROR_ALREADY_EXISTS)return 7;
        auto s=(Shared*)MapViewOfFile(h,FILE_MAP_WRITE,0,0,sizeof(Shared));
        if(!s)return 7;
        s->config=cfg;
        wchar_t exe[32768]{};
        if(!GetModuleFileNameW(nullptr,exe,32768))return 7;
        auto args=wstring(L"--worker ")+token;
        SHELLEXECUTEINFOW si{sizeof si};
        si.fMask=SEE_MASK_NOCLOSEPROCESS|SEE_MASK_NOASYNC;
        si.lpVerb=L"runas";si.lpFile=exe;si.lpParameters=args.c_str();si.nShow=SW_HIDE;
        if(!ShellExecuteExW(&si))return 3;
        bool sent=false;
        for(int i=0;;i++){
            if(s->ready&&!sent){ready();sent=true;}
            if(WaitForSingleObject(si.hProcess,50)==WAIT_OBJECT_0)break;
            if(i>600)return 7;
        }
        DWORD code;
        if(!GetExitCodeProcess(si.hProcess,&code))return 7;
        if(code)return code;
        r=s->result;
    }
    if(!r.count)return 8;
    emitResult(r,cfg.seconds);
    return 0;
}catch(int code){return code;}catch(...){return 9;}
