#include "bindings.h"
#include <windows.h>
#include <roapi.h>
#include <winrt/Windows.Data.Json.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Networking.Sockets.h>
#include <winrt/Windows.Storage.Streams.h>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <memory>
#include <string>

namespace dashboard {
namespace {
using namespace winrt;
using namespace winrt::Windows::Data::Json;
using namespace winrt::Windows::Foundation;
using namespace winrt::Windows::Networking::Sockets;
using namespace winrt::Windows::Storage::Streams;

// Same show_app_binding message as SteamVR's desktop settings.
// OpenBindingUI alone can substitute the caller's app key and select Index.
struct DesktopBindings {
    const char* app;
    const char* controller;
    MessageWebSocket socket{nullptr};
    std::shared_ptr<handle> registered;

    static void finish(auto operation) {
        if (operation.wait_for(std::chrono::seconds(1)) != AsyncStatus::Completed) {
            operation.Cancel();
            throw hresult_error(E_FAIL);
        }
        operation.GetResults();
    }

    void send(hstring const& text) {
        DataWriter writer(socket.OutputStream());
        writer.WriteString(text);
        finish(writer.StoreAsync());
        writer.DetachStream();
    }

    void connect() {
        registered = std::make_shared<handle>(check_pointer(CreateEventW(nullptr, TRUE, FALSE, nullptr)));
        socket = MessageWebSocket();
        socket.Control().MessageType(SocketMessageType::Utf8);
        socket.Control().MaxMessageSize(4096);
        socket.SetRequestHeader(L"Origin", L"http://127.0.0.1:27062");
        socket.MessageReceived([event = registered](auto const&, auto const& args) {
            try {
                auto reader = args.GetDataReader();
                auto reply = JsonObject::Parse(reader.ReadString(reader.UnconsumedBufferLength()));
                if (reply.GetNamedString(L"type") == L"mailbox_registered" &&
                    reply.GetNamedNumber(L"message_id") == 1 &&
                    !_wcsicmp(reply.GetNamedString(L"mailbox_name").c_str(), L"bindingui/Desktop"))
                    SetEvent(event->get());
            } catch (hresult_error const&) {} // Ignore unrelated or malformed replies.
        });
        finish(socket.ConnectAsync(Uri(L"ws://127.0.0.1:27062/")));
        const auto name = L"psvrp_bindings/" + to_hstring(uint32_t(GetCurrentProcessId()));
        send(L"mailbox_open " + name);
        send(L"mailbox_send web_server_mailbox {\"type\":\"request_mailbox_registration_notification\","
             L"\"mailbox_name\":\"bindingui/Desktop\",\"message_id\":1,\"returnAddress\":\"" + name + L"\"}");
    }

    bool ready(DWORD timeout) const {
        return WaitForSingleObject(registered->get(), timeout) == WAIT_OBJECT_0;
    }

    void show(bool launched) {
        // SteamVR also queues its own initial app selection on registration.
        // Let that dispatch first when we had to create the desktop window.
        if (launched) Sleep(200);
        JsonObject request;
        request.SetNamedValue(L"type", JsonValue::CreateStringValue(L"show_app_binding"));
        request.SetNamedValue(L"app_key", JsonValue::CreateStringValue(to_hstring(app)));
        request.SetNamedValue(L"controller_type", JsonValue::CreateStringValue(to_hstring(controller)));
        // The mailbox has no navigation acknowledgement. Only observe new
        // lines in this session's desktop log during the button press.
        wchar_t dir[32768]{};
        const auto n = GetEnvironmentVariableW(L"VR_LOG_PATH", dir, DWORD(std::size(dir)));
        std::ifstream log;
        if (n && n < std::size(dir))
            log.open(std::filesystem::path(dir) / L"vrwebhelper_controllerbinding_desktop.txt",
                     std::ios::binary | std::ios::ate);
        const auto message = L"mailbox_send bindingui/Desktop " + request.Stringify();
        send(message);
        if (!log.is_open()) {
            Sleep(1000);
        } else {
            std::string lines;
            const auto until = GetTickCount64() + 3500;
            ULONGLONG first = 0;
            while (GetTickCount64() < until && lines.size() < 65536) {
                char buffer[4096];
                log.clear();
                log.read(buffer, sizeof buffer);
                lines.append(buffer, size_t(log.gcount()));
                const auto state = bindingLoad(lines, app);
                if (state == BindingLoad::Both || state == BindingLoad::Superseded) return;
                if (state == BindingLoad::First && !first) first = GetTickCount64();
                if (first && GetTickCount64() - first >= 150) break;
                Sleep(25);
            }
            if (!first) return;
        }
        // At most one reload, after the controller switch. No saves or
        // selection changes via the SteamVR binding configuration API.
        send(message);
    }
};
} // namespace

int openBindings() {
    using namespace vr;
    EVRInitError init{};
    auto* system = VR_Init(&init, VRApplication_Background);
    if (!system) return 2;
    struct Shutdown { ~Shutdown() { VR_Shutdown(); } } shutdown;
    auto* apps = VRApplications();
    auto* input = VRInput();
    if (!apps || !input) return 3;
    char key[k_unMaxApplicationKeyLength]{};
    const auto pid = apps->GetCurrentSceneProcessId();
    const bool scene = pid && apps->GetApplicationKeyByProcessId(pid, key, sizeof key) == VRApplicationError_None && key[0];
    const auto target = bindingTarget(VRSettings(), *apps, scene ? key : nullptr);
    auto open = [&] {
        return input->OpenBindingUI(target.app,
            k_ulInvalidActionSetHandle, k_ulInvalidInputValueHandle, true) == VRInputError_None;
    };
    if (!target.controller || FAILED(RoInitialize(RO_INIT_MULTITHREADED))) return open() ? 0 : 4;
    struct Apartment { ~Apartment() { RoUninitialize(); } } apartment;
    DesktopBindings desktop{target.app, target.controller};
    return openGestureEditor(desktop, open) ? 0 : 4;
}
} // namespace dashboard
