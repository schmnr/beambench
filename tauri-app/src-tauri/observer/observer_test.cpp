#define wmain observer_main
#include "observe.cpp"
#undef wmain
#include <cassert>
int main(){
    for(int v:{0,1}){
        Observer o{{4,0,0,1}};
        wcscpy_s(o.device,L"\\Device\\Serial0");
        EVENT_RECORD e{};
        e.EventHeader.ProviderId=serial;
        e.EventHeader.Flags=EVENT_HEADER_FLAG_64_BIT_HEADER;
        auto& d=e.EventHeader.EventDescriptor;
        d.Version=v;
        BYTE data[128]{};
        e.UserData=data;
        int start=v?32:36;
        DWORD bytes=32;
        e.UserDataLength=start+bytes;
        d.Id=12;
        data[v?8:16]=8;
        memcpy(data+start,L"\\Device\\Serial1",bytes);
        o.event(&e);assert(!o.object);
        memcpy(data+start,o.device,bytes);
        o.event(&e);assert(o.object==8);
        memset(data,0,sizeof data);
        d.Id=15;
        data[v?16:24]=7;
        data[v?36:40]=77;
        o.event(&e);assert(!o.result.count);
        data[v?16:24]=8;
        o.event(&e);assert(o.result.count==1 && o.result.bytes==77 && o.result.inbound==1);
        d.Id=16;
        o.event(&e);assert(o.result.count==2 && o.result.bytes==154 && o.result.inbound==1);
        d.Id=14;data[v?8:16]=8;
        o.event(&e);assert(!o.object);
        d.Id=15;
        o.event(&e);assert(o.result.count==2);
    }
    puts("Serial fixtures passed");
}
