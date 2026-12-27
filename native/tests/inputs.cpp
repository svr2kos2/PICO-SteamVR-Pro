// Read-only diagnostic. Does not start SteamVR or retain a tracking history.
#include "psvrp_inputs.h"
#include <charconv>
#include <cstdio>
#include <cstring>

int main(int argc,char** argv) {
    unsigned seconds=0;
    if (argc==3 && !std::strcmp(argv[1],"--seconds")) {
        auto end=argv[2]+std::strlen(argv[2]);
        auto result=std::from_chars(argv[2],end,seconds);
        if (result.ptr!=end || result.ec!=std::errc{}) seconds=0;
    }
    if (!seconds || seconds>120) {
        std::fprintf(stderr,"Usage: inputs.exe --seconds 1..120\n");
        return 1;
    }
    using namespace psvrp::inputs;
    Reader reader;
    unsigned count=0,gaze=0,offline=0;
    uint32_t last=0;
    auto start=GetTickCount64(),next=start;
    while (GetTickCount64()-start<seconds*1000u) {
        if (reader.open()) {
            if (auto sample=reader.poll()) {
                if (!count || sample->sequence!=last) {
                    last=sample->sequence;
                    ++count;
                    gaze+=(sample->flags&gaze_valid)!=0;
                }
                if (GetTickCount64()>=next) {
                    std::printf("pid=%u age_ms=%llu flags=%u samples=%u gaze=%u\n",
                                sample->pid,GetTickCount64()-sample->tick_ms,sample->flags,count,gaze);
                    std::fflush(stdout);
                    next=GetTickCount64()+1000;
                }
            } else ++offline;
            Sleep(3);
        } else Sleep(100);
    }
    std::printf("total samples=%u gaze=%u offline_polls=%u\n",count,gaze,offline);
    return count ? 0 : 2;
}
