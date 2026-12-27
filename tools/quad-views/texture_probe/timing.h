#pragma once
#include "dimensions.h"
#include <windows.h>
#include <cstdint>
#include <cstdio>

namespace texture_probe::timing {
constexpr unsigned slots=12, capacity=4096;
struct Present {
    int64_t us;
    LONG ready,before,after;
    unsigned base[2],inset[2];
    uint64_t completedAtPresent;
};
struct Shared {
    LONG ready,before,after,count,failed,queued;
    LONG readers[slots]; // -1 for a writer, otherwise outstanding GPU reads
    Present events[capacity];
};
inline LONG load(LONG& value) {return InterlockedCompareExchange(&value,0,0);}
inline int64_t now() {
    static const auto hz=[](){LARGE_INTEGER f;QueryPerformanceFrequency(&f);return f.QuadPart;}();
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart/hz*1000000+t.QuadPart%hz*1000000/hz;
}
inline bool enabled() {
    wchar_t flag[2]{};
    return GetEnvironmentVariableW(L"PSVRP_TIMING_PROBE",flag,2)==1 && flag[0]==L'1';
}
struct Mapping {
    HANDLE file{};
    Shared* data{};
    DWORD server{},app{};
    Mapping()=default;
    Mapping(const Mapping&)=delete;
    ~Mapping(){close();}
    void close() {
        if(data)UnmapViewOfFile(data);
        if(file)CloseHandle(file);
        file=nullptr;
        data=nullptr;
    }
    void name(wchar_t (&s)[96],unsigned index) const {
        swprintf_s(s,L"Local\\PSVRP_Timing_%lu_%lu_%u",server,app,index);
    }
    bool open(DWORD owner,DWORD client,bool create) {
        server=owner;
        app=client;
        wchar_t s[96];
        name(s,slots);
        if(create) {
            file=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Shared),s);
            if(!file || GetLastError()==ERROR_ALREADY_EXISTS)return false;
        } else file=OpenFileMappingW(FILE_MAP_WRITE,FALSE,s);
        if(!file)return false;
        data=static_cast<Shared*>(MapViewOfFile(file,FILE_MAP_WRITE,0,0,sizeof(Shared)));
        return data!=nullptr;
    }
};
}
