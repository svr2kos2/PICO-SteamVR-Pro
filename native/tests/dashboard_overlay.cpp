// Companion for the ignored Tauri hidden_dashboard test. Real windowless
// WebView2, pipe, OpenVR event structs and WIC decode, no SteamVR or HMD.
#include "../dashboard/surface.h"

using namespace dashboard;

int main() {
    Canvas canvas;
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED)) ||
        FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&canvas.factory)))) return 1;
    Buffer payload, keyboard;
    if (!readPacket(payload, 4 << 20) || payload.empty()) return 2;
    Pointer pointer;
    auto click = [&](float x, float y) {
        vr::VREvent_t e{};
        e.data.mouse = {x, y, vr::VRMouseButton_Left, 0};
        for (auto type : {vr::VREvent_MouseMove, vr::VREvent_MouseButtonDown, vr::VREvent_MouseButtonUp}) {
            e.eventType = type;
            pointer.event(e);
        }
        std::fflush(stdout);
    };
    auto frame = [&] {
        std::puts("frame");
        std::fflush(stdout);
        return readPacket(payload, 8 << 20) && readPacket(keyboard, 257) && canvas.decode(payload);
    };
    std::puts("show");
    std::fflush(stdout);
    Sleep(800);
    if (!frame()) return 3;
    click(78, 352); // Settings
    Sleep(150);
    click(900, 504); // Theme
    Sleep(150);
    if (!frame()) return 4;
    click(510, 376); // Light
    Sleep(250);
    if (!frame() || canvas.pixels[0] != 255) return 5;
    click(900, 504);
    Sleep(150);
    click(510, 328); // Dark
    Sleep(250);
    if (!frame() || canvas.pixels[0] >= 64 || canvas.pixels[3] != 255) return 6;
    if (canvas.pixels[0] != canvas.pixels[1] || canvas.pixels[0] != canvas.pixels[2]) return 7;
    std::puts("hide");
    std::fflush(stdout);
    return 0;
}
