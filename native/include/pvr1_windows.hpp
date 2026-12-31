#pragma once

#include "pvr1.hpp"
#include <windows.h>
#include <new>
#include <cwchar>
#include <string>
#include <system_error>

namespace pvr1 {
inline constexpr wchar_t mapping_name[] = L"Local\\PSVRP_Pro_Stream_1";

// Open the mapping-specific wake hint once, before starting the encoder.
// A missing capability or late/coalesced signal never affects slot ownership.
class FrameEvent {
    HANDLE handle_ = nullptr;
public:
    FrameEvent() = default;
    FrameEvent(const FrameEvent&) = delete;
    FrameEvent& operator=(const FrameEvent&) = delete;
    ~FrameEvent() { if (handle_) CloseHandle(handle_); }
    void open(Layout& slot) noexcept {
        close(slot);
        if (!slot.event_pid) return;
        wchar_t name[80]{};
        if (std::swprintf(name, 80, L"Local\\PSVRP_Pro_Frame_%08X_%08X%08X",
                          slot.event_pid, slot.event_high, slot.event_low) < 0) return;
        handle_ = OpenEventW(EVENT_MODIFY_STATE, FALSE, name);
        if (handle_) Atomic(slot.event_ready).store(1, std::memory_order_release);
    }
    void close(Layout& slot) noexcept {
        Atomic(slot.event_ready).store(0, std::memory_order_release);
        if (handle_) CloseHandle(handle_);
        handle_ = nullptr;
    }
    void notify(Layout& slot) noexcept {
        if (handle_ && !SetEvent(handle_)) close(slot);
    }
};

// The host creates and initializes the mapping first. A second producer is
// refused even when both instances are in the same process.
class ProducerMapping {
    HANDLE lease_ = nullptr;
    HANDLE mapping_ = nullptr;
    Layout* layout_ = nullptr;

    [[noreturn]] static void fail(DWORD code, const char* what) {
        throw std::system_error(static_cast<int>(code), std::system_category(), what);
    }

    struct Empty {};
    explicit ProducerMapping(Empty) noexcept {}

public:
    ProducerMapping(const ProducerMapping&) = delete;
    ProducerMapping& operator=(const ProducerMapping&) = delete;

    explicit ProducerMapping(const std::wstring& name = mapping_name) : ProducerMapping(Empty{}) {
        if (!name.starts_with(L"Local\\") || name.size() <= 6 ||
            name.find(L'\\', 6) != std::wstring::npos || name.find(L'\0') != std::wstring::npos)
            fail(ERROR_INVALID_NAME, "Local mapping name required");

        const auto lease_name = name + L"_Producer";
        lease_ = CreateMutexW(nullptr, FALSE, lease_name.c_str());
        const auto status = GetLastError();
        if (!lease_ || status == ERROR_ALREADY_EXISTS) fail(status, "PVR1 producer lease");

        mapping_ = OpenFileMappingW(FILE_MAP_WRITE, FALSE, name.c_str());
        if (!mapping_) fail(GetLastError(), "OpenFileMappingW");
        auto* view = MapViewOfFile(mapping_, FILE_MAP_WRITE, 0, 0, mapping_size);
        if (!view) fail(GetLastError(), "MapViewOfFile");
        // Trivial default initialization leaves the host's bytes unchanged.
        layout_ = ::new (view) Layout;
        if (!configured(*layout_)) fail(ERROR_INVALID_DATA, "PVR1 configuration");
    }

    ~ProducerMapping() {
        if (layout_) UnmapViewOfFile(layout_);
        if (mapping_) CloseHandle(mapping_);
        if (lease_) CloseHandle(lease_);
    }

    Layout& slot() const noexcept { return *layout_; }
};
}  // namespace pvr1
