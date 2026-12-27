// Feed the virtual microphone's render pin. Its AUX endpoint is normally
// disabled in Windows. Do not enable it or change the user's audio policy.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <winioctl.h>
#include <mmreg.h>
#include <ks.h>
#include <ksmedia.h>
#include <setupapi.h>
#include <cfgmgr32.h>
#include <initializer_list>
#include <new>
#include <cwchar>
#include <cstring>

namespace {
constexpr unsigned frames = 480;  // one PSA1 mono block at 48 kHz

// Bind to the parent of the selected Windows capture endpoint, never an
// audio index or a user-editable friendly name.
DWORD openFilter(const wchar_t* endpoint, HANDLE& filter) {
    wchar_t mmdev[MAX_DEVICE_ID_LEN], parent[MAX_DEVICE_ID_LEN];
    DEVINST node, adapter;
    if (std::wcslen(endpoint) + _countof(L"SWD\\MMDEVAPI\\") > _countof(mmdev) ||
        swprintf_s(mmdev, L"SWD\\MMDEVAPI\\%s", endpoint) < 0 ||
        CM_Locate_DevNodeW(&node, mmdev, CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS ||
        CM_Get_Parent(&adapter, node, 0) != CR_SUCCESS ||
        CM_Get_Device_IDW(adapter, parent, MAX_DEVICE_ID_LEN, 0) != CR_SUCCESS)
        return ERROR_NOT_FOUND;
    GUID category = KSCATEGORY_AUDIO;
    HDEVINFO list = SetupDiGetClassDevsW(&category, nullptr, nullptr, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT);
    if (list == INVALID_HANDLE_VALUE) return GetLastError();
    DWORD error = ERROR_NOT_FOUND;
    SP_DEVICE_INTERFACE_DATA iface{sizeof(iface)};
    for (DWORD i = 0; SetupDiEnumDeviceInterfaces(list, nullptr, &category, i, &iface); ++i) {
        SP_DEVINFO_DATA device{sizeof(device)};
        alignas(8) BYTE storage[4096];
        auto detail = reinterpret_cast<SP_DEVICE_INTERFACE_DETAIL_DATA_W*>(storage);
        detail->cbSize = sizeof(*detail);
        wchar_t id[MAX_DEVICE_ID_LEN], service[256]{};
        if (!SetupDiGetDeviceInterfaceDetailW(list, &iface, detail, sizeof(storage), nullptr, &device) ||
            !SetupDiGetDeviceInstanceIdW(list, &device, id, MAX_DEVICE_ID_LEN, nullptr) ||
            _wcsicmp(parent, id) ||
            !SetupDiGetDeviceRegistryPropertyW(list, &device, SPDRP_SERVICE, nullptr,
                                               reinterpret_cast<BYTE*>(service), sizeof(service), nullptr))
            continue;
        constexpr wchar_t prefix[] = L"PicoStreamingMicrophone_";
        auto suffix = wcsrchr(detail->DevicePath, L'\\');
        if (wcsncmp(service, prefix, _countof(prefix) - 1) || !suffix || _wcsicmp(suffix, L"\\wave"))
            continue;
        filter = CreateFileW(detail->DevicePath, GENERIC_READ | GENERIC_WRITE,
                             FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, 0, nullptr);
        error = filter == INVALID_HANDLE_VALUE ? GetLastError() : ERROR_SUCCESS;
        break;
    }
    SetupDiDestroyDeviceInfoList(list);
    return error;
}

DWORD openPin(HANDLE filter, HANDLE& pin) {
    KSPROPERTY prop{KSPROPSETID_Pin, KSPROPERTY_PIN_CTYPES, KSPROPERTY_TYPE_GET};
    ULONG count = 0, bytes;
    if (!DeviceIoControl(filter, IOCTL_KS_PROPERTY, &prop, sizeof(prop), &count, sizeof(count), &bytes, nullptr))
        return GetLastError();
    struct { KSPIN_CONNECT connect; KSDATAFORMAT_WAVEFORMATEX format; } request{};
    auto& c = request.connect;
    c.PinId = ULONG_MAX;
    for (ULONG i = 0; i < count; ++i) {
        KSP_PIN query{prop, i};
        auto read = [&](ULONG key, auto& result) {
            query.Property.Id = key;
            return DeviceIoControl(filter, IOCTL_KS_PROPERTY, &query, sizeof(query), &result,
                                   sizeof(result), &bytes, nullptr);
        };
        KSPIN_DATAFLOW flow{};
        KSPIN_COMMUNICATION comm{};
        if (!read(KSPROPERTY_PIN_DATAFLOW, flow) || !read(KSPROPERTY_PIN_COMMUNICATION, comm))
            return GetLastError();
        if (flow != KSPIN_DATAFLOW_IN || comm != KSPIN_COMMUNICATION_SINK) continue;
        if (c.PinId != ULONG_MAX) return ERROR_DUP_NAME;
        c.PinId = i;
    }
    if (c.PinId == ULONG_MAX) return ERROR_NOT_FOUND;
    c.Interface = {KSINTERFACESETID_Standard, KSINTERFACE_STANDARD_STREAMING, 0};
    c.Medium = {KSMEDIUMSETID_Standard, KSMEDIUM_TYPE_ANYINSTANCE, 0};
    c.Priority = {KSPRIORITY_NORMAL, 1};  // PICO rejects subclass zero
    auto& data = request.format.DataFormat;
    data.FormatSize = sizeof(KSDATAFORMAT) + sizeof(WAVEFORMATEX);
    data.SampleSize = 4;
    data.MajorFormat = KSDATAFORMAT_TYPE_AUDIO;
    data.SubFormat = KSDATAFORMAT_SUBTYPE_PCM;
    data.Specifier = KSDATAFORMAT_SPECIFIER_WAVEFORMATEX;
    request.format.WaveFormatEx = {WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
    return KsCreatePin(filter, &c, GENERIC_WRITE, &pin);
}

struct Packet {
    OVERLAPPED io{};
    KSSTREAM_HEADER header{};
    short samples[frames * 2]{};
    bool pending = false;
    ULONGLONG submitted = 0;
};

struct Mic {
    HANDLE filter = INVALID_HANDLE_VALUE, pin = nullptr;
    Packet packets[4];  // up to 40 ms in flight, no looping audio on disconnect
    unsigned next = 0;

    DWORD state(KSSTATE value) {
        KSPROPERTY cmd{KSPROPSETID_Connection, KSPROPERTY_CONNECTION_STATE, KSPROPERTY_TYPE_SET};
        OVERLAPPED io{};
        io.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!io.hEvent) return GetLastError();
        DWORD bytes, error = ERROR_SUCCESS;
        if (!DeviceIoControl(pin, IOCTL_KS_PROPERTY, &cmd, sizeof(cmd), &value, sizeof(value), &bytes, &io)) {
            error = GetLastError();
            if (error == ERROR_IO_PENDING)
                error = GetOverlappedResult(pin, &io, &bytes, TRUE) ? ERROR_SUCCESS : GetLastError();
        }
        CloseHandle(io.hEvent);
        return error;
    }

    DWORD start(const wchar_t* endpoint) {
        if (auto error = openFilter(endpoint, filter)) return error;
        if (auto error = openPin(filter, pin)) return error;
        for (auto& p : packets) {
            p.io.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            if (!p.io.hEvent) return GetLastError();
        }
        for (auto value : {KSSTATE_ACQUIRE, KSSTATE_PAUSE, KSSTATE_RUN})
            if (auto error = state(value)) return error;
        return ERROR_SUCCESS;
    }

    DWORD write(const BYTE* mono) {
        auto& p = packets[next];
        DWORD bytes;
        if (p.pending && !GetOverlappedResult(pin, &p.io, &bytes, FALSE)) {
            DWORD error = GetLastError();
            if (error != ERROR_IO_INCOMPLETE) return error;
            // Discard excess burst data rather than back up the audio socket.
            return GetTickCount64() - p.submitted > 250 ? ERROR_TIMEOUT : ERROR_SUCCESS;
        }
        HANDLE event = p.io.hEvent;
        p.io = {};
        p.io.hEvent = event;
        ResetEvent(event);
        for (unsigned i = 0; i < frames; ++i) {
            short sample;
            std::memcpy(&sample, mono + i * sizeof(sample), sizeof(sample));
            p.samples[2*i] = p.samples[2*i+1] = sample;
        }
        auto& h = p.header;
        h = {};
        h.Size = sizeof(h);
        h.Data = reinterpret_cast<BYTE*>(p.samples);
        h.DataUsed = h.FrameExtent = sizeof(p.samples);
        h.PresentationTime.Numerator = h.PresentationTime.Denominator = 1;
        p.submitted = GetTickCount64();
        p.pending = !DeviceIoControl(pin, IOCTL_KS_WRITE_STREAM, nullptr, 0, &h, sizeof(h), &bytes, &p.io);
        if (p.pending && GetLastError() != ERROR_IO_PENDING) {
            p.pending = false;
            return GetLastError();
        }
        next = (next + 1) % _countof(packets);
        return ERROR_SUCCESS;
    }

    ~Mic() {
        if (pin && pin != INVALID_HANDLE_VALUE) {
            state(KSSTATE_PAUSE);
            state(KSSTATE_STOP);
            CancelIoEx(pin, nullptr);
            for (auto& p : packets) {
                DWORD bytes;
                if (p.pending) GetOverlappedResult(pin, &p.io, &bytes, TRUE);
                if (p.io.hEvent) CloseHandle(p.io.hEvent);
            }
            CloseHandle(pin);
        }
        if (filter != INVALID_HANDLE_VALUE) CloseHandle(filter);
    }
};
}  // namespace

extern "C" DWORD PicoMicOpen(const wchar_t* endpoint, Mic** handle) {
    if (!endpoint || !handle) return ERROR_INVALID_PARAMETER;
    auto mic = new (std::nothrow) Mic;
    if (!mic) return ERROR_OUTOFMEMORY;
    if (auto error = mic->start(endpoint)) {
        delete mic;
        return error;
    }
    *handle = mic;
    return ERROR_SUCCESS;
}

extern "C" DWORD PicoMicWrite(Mic* mic, const BYTE* mono, DWORD bytes) {
    if (!mic || !mono || bytes != frames * sizeof(short)) return ERROR_INVALID_PARAMETER;
    return mic->write(mono);
}

extern "C" void PicoMicClose(Mic* mic) { delete mic; }
