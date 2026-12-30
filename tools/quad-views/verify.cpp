// ffmpeg -loglevel error -i capture.h265 -f rawvideo -pix_fmt rgb24 - | verify.exe metadata.csv
// One headerless CSV row per decoded frame: width,height,inner,outer,lx,ly,rx,ry.
// VID4: hstack the decoded streams, scale to 1024x512 and supply render side R.
#include "../../native/driver/aadt.h"
#include <algorithm>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>
#include <fcntl.h>
#include <io.h>

namespace {
struct Frame {
    aadt_profile::Profile tier{};
    bool submittedFov{};
    int width, height, inner, outer;
    int x[2], y[2];
    std::vector<unsigned char> pixels;

    bool parse(const std::string& line) {
        std::istringstream fields(line);
        char comma;
        if (!(fields >> width)) return false;
        for (int* n : {&height, &inner, &outer, &x[0], &y[0], &x[1], &y[1]}) {
            if (!(fields >> comma >> *n) || comma != ',') return false;
        }
        if (!(fields >> std::ws).eof() || width < 16 || width > 7680 || width % 16 ||
            height < 8 || height > 3552 || height % 8 ||
            inner < 750 || inner > 1000 || outer < 250 || outer > 670) return false;
        if (tier.valid()) {
            if (unsigned(width)!=tier.width || unsigned(height)!=tier.height ||
                inner!=1000 || unsigned(outer)!=tier.outer)
                return false;
            // Test markers are broad, avoid piping up to 19 GB of raw RGB.
            width=1024;
            height=512;
            for (int e : {0,1})
                if (!tier.validFocus(x[e]) || !tier.validFocus(y[e])) return false;
            return true;
        }
        for (int e : {0,1}) {
            if (x[e] < 0 || x[e] > 2880 || y[e] < 0 || y[e] > 2664 ||
                x[e] % 36 || y[e] % 36) return false;
        }
        return true;
    }

    bool clipped() const {
        if (!tier.valid()) return false;
        // At a quantizer limit the transmitted focus cannot recover the
        // actual viewport centre to within half a marker bit.
        for (int v:{x[0],x[1],y[0],y[1]})
            if (unsigned(v)==tier.first || unsigned(v)==tier.last) return true;
        return false;
    }

    int coordinate(int focus, bool detail, double q, bool vertical) const {
        const int size=vertical?height:width/2;
        if (!tier.valid()) {
            const auto origin=focus/(vertical?3552.:3840.);
            return int(size*packed(detail ? origin+.25*q : q,origin));
        }
        using namespace pvr::aadt;
        const double p=detail ? double(focus)/tier.render+(q-.5)/3 : q;
        // Forward projection through the same piecewise-linear mesh as
        // the compositor, including its two omitted peripheral knots.
        int i=1;
        while (i<int(nodes)-1 && index(i)<p*32) ++i;
        const double f=(p*32-index(i-1))/(index(i)-index(i-1));
        const double px=(1-f)*pixel(tier,i-1,focus)+f*pixel(tier,i,focus);
        return int(px*size/(vertical?tier.height:tier.width));
    }

    // Forward integral from android/shaders/stream.frag. The two shoulders
    // shrink independently when the focus reaches an edge.
    double packed(double p, double a) const {
        const auto ramp = [](double t, double w) {
            return t <= -w ? 0. : t >= w ? t : (t+w)*(t+w)/(4*w);
        };
        const double focus = ramp(p-a, std::min(.035, a))
                           - ramp(p-a-.25, std::min(.035, .75-a));
        return (outer*p + (inner-outer)*focus) / (.75*outer + .25*inner);
    }

    struct Color { int r, g, b; };
    Color sample(int eye, bool detail, double u, double v) const {
        if(detail && submittedFov) {
            u=(eye ? .01 : .19)+.8*u;
            v=.1+.8*v;
        }
        const int w = width/2;
        const int col = coordinate(x[eye],detail,u,false);
        const int row = coordinate(y[eye],detail,v,true);
        Color sum{};
        for (int dy = -1; dy <= 1; ++dy) {
            for (int dx = -1; dx <= 1; ++dx) {
                const int i = std::clamp(row+dy, 0, height-1)*width +
                              eye*w + std::clamp(col+dx, 0, w-1);
                const auto* pixel = pixels.data() + 3*i;
                sum.r += pixel[0]; sum.g += pixel[1]; sum.b += pixel[2];
            }
        }
        return {sum.r/9, sum.g/9, sum.b/9};
    }

    // Use the wide strip farthest from the inset, even when only part of
    // the nearer strip is occluded. Reject ambiguous or colored bits.
    int code(int eye, bool detail) const {
        const double v = detail ? .72 : (y[eye] < (tier.valid()?int(tier.render)/2:1332) ? .91 : .09);
        int id = 0;
        for (int k = 0; k < 8; ++k) {
            const auto [r,g,b] = sample(eye, detail, .25 + (k+.5)/16, v);
            if (std::min({r,g,b}) >= 170) id |= 1 << k;
            else if (std::max({r,g,b}) > 85) return -1;
        }
        return id;
    }
};

enum class Marker { unknown, red, green };
Marker marker(Frame::Color c) {
    if (c.r >= 150 && c.r > std::max(c.g,c.b)+80) return Marker::red;
    if (c.g >= 150 && c.g > std::max(c.r,c.b)+80) return Marker::green;
    return Marker::unknown;
}
} // namespace

int wmain(int argc, wchar_t** argv) {
    const bool submittedFov=argc==4 && !std::wcscmp(argv[3],L"--submitted-fov");
    if ((argc != 2 && argc != 3 && !submittedFov) || _setmode(_fileno(stdin), _O_BINARY) < 0) {
        std::fprintf(stderr, "Usage: verify.exe metadata.csv [VID4-render-side [--submitted-fov]] < frames.rgb24\n");
        return 2;
    }
    std::ifstream csv{std::filesystem::path(argv[1])};
    Frame f{};
    f.submittedFov=submittedFov;
    if(argc>=3){
        f.tier=aadt_profile::profile(_wtoi(argv[2]));
        if(!f.tier.valid())return 2;
    }
    unsigned total=0, red=0, green=0, matched=0, failed=0, unknown=0, clipped=0;
    for (std::string line; std::getline(csv,line);) {
        if (!f.parse(line)) {
            std::fprintf(stderr, "Invalid metadata at row %u\n", total+1);
            return 2;
        }
        f.pixels.resize(size_t(f.width)*f.height*3);
        if (std::fread(f.pixels.data(),1,f.pixels.size(),stdin) != f.pixels.size()) {
            std::fprintf(stderr, "Short rgb24 input at row %u\n", total+1);
            return 2;
        }
        ++total;
        if (f.clipped()) { ++clipped; continue; }
        const auto left = marker(f.sample(0,true,.5,.5));
        const auto right = marker(f.sample(1,true,.5,.5));
        red += left == Marker::red;
        green += right == Marker::green;
        if (left == Marker::unknown || right == Marker::unknown) {
            ++unknown; // SteamVR startup, dashboard or an obscured probe.
            continue;
        }
        const int wl=f.code(0,false), wr=f.code(1,false), dl=f.code(0,true), dr=f.code(1,true);
        const bool colors = left == Marker::red && right == Marker::green;
        if (colors && std::min({wl,wr,dl,dr}) < 0) {
            ++unknown;
        } else if (colors && wl == wr && wl == dl && wl == dr) {
            ++matched;
        } else if (++failed <= 8) {
            std::fprintf(stderr, "Mismatch at row %u: wide=L%d/R%d detail=L%d/R%d colors=%s\n",
                         total,wl,wr,dl,dr,colors?"ok":"wrong");
        }
    }
    if (!csv.eof() || std::fgetc(stdin) != EOF || std::ferror(stdin)) {
        std::fprintf(stderr, "Unreadable metadata, trailing rgb24 data or pipe error\n");
        return 2;
    }
    std::printf("frames=%u left_red=%u right_green=%u matched=%u failed=%u unknown=%u clipped=%u\n",
                total,red,green,matched,failed,unknown,clipped);
    return matched >= 30 && failed == 0 ? 0 : 1;
}
