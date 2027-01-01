// One process per managed SteamVR session. The only input surface is a
// dedicated WebView in the tray process, never the user's Windows desktop.
#include "surface.h"
#include "beam.h"
#include <wincrypt.h>
#include <charconv>
#include <string_view>

namespace {
using namespace dashboard;
void keyboardDone(vr::IVROverlay& api) {
    char text[257]{}, encoded[360]{};
    api.GetKeyboardText(text, sizeof text);
    DWORD size = sizeof encoded;
    if (!text[0]) std::puts("text ");
    else if (CryptBinaryToStringA(reinterpret_cast<BYTE*>(text), DWORD(strnlen_s(text, sizeof text)),
             CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, encoded, &size)) std::printf("text %s\n", encoded);
}

int run(HANDLE server, Buffer& logo) {
    vr::EVRInitError err{};
    auto* system = vr::VR_Init(&err, vr::VRApplication_Overlay);
    if (!system) return 2;
    struct Shutdown { ~Shutdown() { vr::VR_Shutdown(); } } shutdown;
    auto* api = vr::VROverlay();
    vr::VROverlayHandle_t main{}, thumb{};
    if (!api || api->CreateDashboardOverlay("psvrp.control.panel", "PICO SteamVR Pro", &main, &thumb)) return 3;
    int adapter{};
    system->GetDXGIOutputInfo(&adapter);
    Canvas canvas;
    const auto side = UINT(std::sqrt(logo.size() / 4));
    if (!side || side * side * 4 != logo.size() || !canvas.init(adapter) ||
        api->SetOverlayRaw(thumb, logo.data(), side, side, 4) ||
        api->SetOverlayWidthInMeters(main, 2.5f) ||
        api->SetOverlayMouseScale(main, &mouseScale) ||
        api->SetOverlayInputMethod(main, vr::VROverlayInputMethod_Mouse) ||
        api->SetOverlayFlag(main, vr::VROverlayFlags_SendVRSmoothScrollEvents, true)) return 4;
    for (size_t i = 3; i < canvas.pixels.size(); i += 4) canvas.pixels[i] = 255;
    if (!canvas.submit(*api, main)) return 5;

    bool visible = false, pending = false;
    unsigned failedFrames = 0;
    ULONGLONG nextFrame{};
    Buffer png, keyboard;
    Pointer pointer;
    ControllerBeam beam(*api,*system);
    for (;;) {
        DWORD available{};
        if (!PeekNamedPipe(GetStdHandle(STD_INPUT_HANDLE), nullptr, 0, nullptr, &available, nullptr)) break;
        vr::VREvent_t event{};
        while (system->PollNextEvent(&event, sizeof event)) {
            if (event.eventType == vr::VREvent_Quit) {
                system->AcknowledgeQuit_Exiting();
                return 0;
            }
        }
        const bool tracking=beam.tick();
        // Never fill stdout with laser motion while the other end is writing
        // a large frame to stdin. Drain the reply before the next event batch.
        if (pending && !available) {
            if (WaitForSingleObject(server, 2) != WAIT_TIMEOUT) break;
            continue;
        }
        const bool show = api->IsOverlayVisible(main);
        if (pending) {
            if (!readPacket(png, 8 << 20) || !readPacket(keyboard, 257)) break;
            pending = false;
            if (show) {
                if (canvas.decode(png)) {
                    failedFrames = 0;
                    if (!canvas.submit(*api, main)) return 5;
                } else if (++failedFrames >= 15) return 6;
            }
            if (show && !keyboard.empty() && !keyboard.back()) {
                api->ShowKeyboardForOverlay(main, vr::k_EGamepadTextInputModeNormal,
                    vr::k_EGamepadTextInputLineModeSingleLine, vr::KeyboardFlag_Modal,
                    "PICO SteamVR Pro", 64, reinterpret_cast<char*>(keyboard.data()), 1);
            }
        }
        if (show != visible) {
            if (!show) pointer.leave();
            visible = show;
            std::puts(show ? "show" : "hide");
        }
        while (api->PollNextOverlayEvent(main, &event, sizeof event)) {
            if (event.eventType == vr::VREvent_KeyboardDone) keyboardDone(*api);
            else if (visible) pointer.event(event);
        }
        pointer.flush();
        // Pull at most one frame at a time, only while the tab is visible.
        const auto now = GetTickCount64();
        if (visible && !pending && now >= nextFrame) {
            std::puts("frame");
            pending = true;
            nextFrame = now + 40;
        }
        if (std::fflush(stdout) != 0 || WaitForSingleObject(server, visible ? 5 : tracking ? 10 : 80) != WAIT_TIMEOUT) break;
    }
    api->DestroyOverlay(main);
    return 0;
}
} // namespace

int main(int argc, char** argv) {
    if (argc != 2 || GetFileType(GetStdHandle(STD_INPUT_HANDLE)) != FILE_TYPE_PIPE) return 1;
    DWORD pid{};
    const auto end = argv[1] + std::string_view(argv[1]).size();
    auto parsed = std::from_chars(argv[1], end, pid);
    if (parsed.ec != std::errc{} || parsed.ptr != end || !pid) return 1;
    HANDLE server = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!server) return 1;
    wchar_t path[32768]{};
    DWORD size = DWORD(std::size(path));
    dashboard::Buffer logo;
    int result = 1;
    if (QueryFullProcessImageNameW(server, 0, path, &size) && size >= 13 &&
        !_wcsicmp(path + size - 13, L"\\vrserver.exe") && dashboard::readPacket(logo, 4 << 20) &&
        WaitForSingleObject(server, 0) == WAIT_TIMEOUT && SUCCEEDED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) {
        result = run(server, logo);
        CoUninitialize();
    }
    CloseHandle(server);
    return result;
}
