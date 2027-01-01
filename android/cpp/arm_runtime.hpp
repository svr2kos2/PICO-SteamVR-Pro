#pragma once
#include "common.hpp"
#include <cstdio>
#include <link.h>
#include <fstream>

// Verified B3110 builds only: 6.3.1 and 6.4.0. Match the ELF GNU build ID
// recorded for this project's XRRuntime before using the in-process ABI from
// xr-arm-overlay/main.cpp, then set oxr_session::is_spatial (0x13000 + 0xc69
// on 6.3.1, 0x15000 + 0x911 on 6.4.0). Never guess new offsets.
namespace arm_runtime {
struct RuntimeProfile {
    uint8_t buildId[20];
    uintptr_t markOffset;
    size_t sessionGate;
};
constexpr RuntimeProfile profiles[] = {
    // B3110 6.3.1 (XRRuntime 2.2.0 / 202000830)
    {{0xcb,0x05,0x3a,0xb7,0xaf,0xef,0xc2,0x57,0x15,0xa7,
      0xf3,0x94,0xc4,0xaf,0x9b,0x83,0xce,0x4c,0x0a,0x62},
     0x131d94, 0x13000 + 0xc69},
    // B3110 6.4.0 (XRRuntime 2.2.0 / 202000855)
    {{0x10,0xf1,0x0b,0x0e,0x09,0xfb,0xb6,0x6e,0xcf,0x41,
      0x0b,0x84,0x10,0x65,0xa9,0xbd,0xe9,0xa2,0xa9,0x34},
     0x13de94, 0x15000 + 0x911},
    // B3110 6.4.0 (XRRuntime 2.2.0 / 202000874). The API class entry
    // moved. Session creation and action sync still agree on is_spatial.
    {{0x25,0xca,0x66,0xdf,0xe3,0x53,0xa9,0x71,0x9a,0x5f,
      0xda,0xa1,0xa5,0x92,0x9d,0x45,0x68,0xcb,0x56,0xad},
     0x13e434, 0x15000 + 0x911},
};
struct RuntimeMatch {
    uintptr_t base = 0;
    const RuntimeProfile* profile = nullptr;
};
int matchRuntime(dl_phdr_info* i, size_t, void* result) {
    if (!i->dlpi_name || !strstr(i->dlpi_name,"libpxrruntime.so")) return 0;
    const RuntimeProfile* matched=nullptr;
    for (int n=0;n<i->dlpi_phnum;n++) {
        const auto& p=i->dlpi_phdr[n];
        if (p.p_type!=PT_NOTE) continue;
        auto ptr=i->dlpi_addr+p.p_vaddr;
        const auto end=ptr+p.p_filesz;
        while (ptr+sizeof(Elf64_Nhdr)<=end) {
            auto note=*reinterpret_cast<const Elf64_Nhdr*>(ptr);
            ptr+=sizeof(note);
            const auto desc=ptr+((size_t(note.n_namesz)+3)&~size_t(3));
            const auto next=desc+((size_t(note.n_descsz)+3)&~size_t(3));
            if (next>end) break;
            if (note.n_type==NT_GNU_BUILD_ID && note.n_namesz==4 &&
                !memcmp(reinterpret_cast<const void*>(ptr),"GNU",4)) {
                for (const auto& profile:profiles) {
                    if (note.n_descsz==sizeof(profile.buildId) &&
                        !memcmp(reinterpret_cast<const void*>(desc),profile.buildId,
                                sizeof(profile.buildId))) {
                        matched=&profile;
                        break;
                    }
                }
            }
            ptr=next;
        }
    }
    if (!matched) return 0;
    bool entry=false;
    for (int n=0;n<i->dlpi_phnum;n++) {
        const auto& p=i->dlpi_phdr[n];
        if (p.p_type==PT_LOAD && (p.p_flags & (PF_R|PF_X))==(PF_R|PF_X) &&
            p.p_vaddr<=matched->markOffset && matched->markOffset+4<=p.p_vaddr+p.p_memsz) {
            entry=true;
            break;
        }
    }
    if (!entry) return 0;
    *static_cast<RuntimeMatch*>(result)={i->dlpi_addr,matched};
    return 1;
}
void checkSession(XrSession s, size_t gate) {
    if (!gate) return;
    // Android arm64 heap pointers may have an allocation tag in the top
    // byte. /proc/self/maps uses the virtual address without the tag.
    // Only normalize for range comparison. Preserve the tag for access.
    const auto base=reinterpret_cast<uintptr_t>(s)&0x00ffffffffffffffUL;
    std::ifstream maps("/proc/self/maps");
    std::string line;
    while (std::getline(maps,line)) {
        uintptr_t lo,hi;
        char access[5]{};
        if (sscanf(line.c_str(),"%lx-%lx %4s",&lo,&hi,access)!=3 || lo>base ||
            hi<=base || hi-base<=gate || strncmp(access,"rw",2)) continue;
        auto flag=reinterpret_cast<volatile uint8_t*>(s)+gate;
        require(*flag<=1,"Unexpected PICO session layout");
        *flag=1;
        return;
    }
    throw std::runtime_error("Unsupported PICO session mapping");
}

size_t prepare() {
    RuntimeMatch match;
    dl_iterate_phdr(matchRuntime,&match);
    require(match.base && match.profile,"Unrecognized PICO XRRuntime build for arm composition");
    require(*reinterpret_cast<const uint32_t*>(match.base+match.profile->markOffset)==0xa9bf7bfd,
            "Unexpected PICO runtime entry");
    CHECK(reinterpret_cast<XrResult (*)(uint64_t)>(match.base+match.profile->markOffset)(0x18));
    return match.profile->sessionGate;
}
} // namespace arm_runtime
