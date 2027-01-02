#include "pvr1_windows.hpp"

#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <vector>

namespace {
using namespace pvr1;

void require(bool value, const char* msg) {
    if (!value) throw std::runtime_error(msg);
}

template<typename F>
void wait_for(F ready) {
    const auto start = GetTickCount64();
    while (!ready()) {
        if (GetTickCount64() - start > 30'000) throw std::runtime_error("PVR1 timeout");
        Sleep(1);
    }
}

Sample wait_pose(Layout& slot, u64 id) {
    std::optional<Sample> pose;
    wait_for([&] {
        pose = read_pose(slot);
        return pose && pose->pose.id == id;
    });
    require(pose->arrival_qpc != 0, "missing pose arrival QPC");
    return *pose;
}

std::vector<byte> load_access_unit(const std::filesystem::path& file) {
    const auto size = std::filesystem::file_size(file);
    require(size > 0 && size <= max_hevc, "invalid HEVC size");
    std::vector<byte> data(static_cast<std::size_t>(size));
    std::ifstream stream(file, std::ios::binary);
    stream.read(reinterpret_cast<char*>(data.data()), static_cast<std::streamsize>(size));
    require(stream.good(), "cannot read HEVC");
    return data;
}

// Duplicate a synthetic eye for the VID4 transport fixture.
std::vector<byte> pair_bytes(std::span<const byte> eye) {
    std::vector<byte> data(eye.begin(),eye.end());
    data.insert(data.end(),eye.begin(),eye.end());
    const auto length=static_cast<u32>(eye.size());
    const auto* p=reinterpret_cast<const byte*>(&length);
    data.insert(data.end(),p,p+4);
    return data;
}
void probe(Layout& slot, const std::filesystem::path& file) {
    const auto hevc = load_access_unit(file);
    std::vector<byte> aux(aux_bytes);
    aux[0] = 255;
    const auto sample = wait_pose(slot, 1);
    const auto pair=pair_bytes(hevc);
    Picture frame{sample.pose, pair, aux};
    frame.left=frame.right={2602,2602};
    require(try_publish(slot, frame, GetTickCount64()) == Result::published, "cannot publish probe");
    wait_for([&] { return writable(slot); });
}

// Deliberately tiny NAL headers and sentinel bytes. This exercises IPC and
// access-unit classification only. Use --probe for a real encoded picture.
void interop(Layout& slot) {
    FrameEvent wake;
    wake.open(slot);
    require(Atomic(slot.event_ready).load()==1, "event handshake failed");
    constexpr byte key[] = {0,0,0,1,64,1,2, 0,0,1,66,1,2, 0,0,1,68,1,2, 0,0,1,38,1,0x91};
    constexpr byte delta[] = {0,0,1,2,1,0x92};
    constexpr u64 first = 0x12345678abcdef01ULL;
    const auto sample = wait_pose(slot, first);
    require(sample.pose.values == Values{1, -2, 3, 0, 0, 0, 1, .064f}, "wrong pose");
    require(fresh(sample, sample.pose.tick_ms + 250)
            && !fresh(sample, sample.pose.tick_ms + 251)
            && !fresh(sample, sample.pose.tick_ms - 1), "pose lifetime");
    require(slot.header.mbps == 120 && slot.header.fps == 90
            && slot.header.tan_half == 1.25f, "wrong settings");

    std::vector<byte> aux(aux_bytes, 0x8a);
    const auto keys=pair_bytes(key), deltas=pair_bytes(delta);
    Picture frame{sample.pose, keys, {}};
    frame.left={2602,2602}; frame.right={2377,2377};
    require(try_publish(slot, frame, GetTickCount64()) == Result::invalid, "accepted missing auxiliary plane");
    require(writable(slot), "invalid publish changed ownership");
    frame.aux = aux;
    frame.focus_ns = 0x123456789ULL;
    frame.encode_us = 900;
    frame.published_qpc = 1001;
    frame.copy_qpc = 1002;
    frame.submit_qpc = 1003;
    require(try_publish(slot, frame, GetTickCount64()) == Result::published, "first publish");
    wake.notify(slot);
    // Rust will not poll the first slot before this signal.
    require(try_publish(slot, frame, GetTickCount64()) == Result::busy, "overwrote unacknowledged frame");
    std::cout << "ready" << std::endl;
    wait_for([&] { return writable(slot); });

    const auto next = wait_pose(slot, first + 1);
    std::fill(aux.begin(), aux.end(), static_cast<byte>(0x8b));
    Picture second{next.pose, deltas, aux};
    second.left=second.right={2602,2602};
    require(try_publish(slot, second, GetTickCount64()) == Result::published, "second publish");
    wake.notify(slot);
    wait_for([&] { return writable(slot); });
    require(Atomic(slot.header.ack).load() == 4, "wrong second ACK");
    require(slot.aux_cap == aux1, "missing AUX1 capability");
    Picture constant{next.pose, deltas, {}};
    constant.left=constant.right={2602,2602};
    constant.opaque_aux = true;
    constant.live_depth = true;
    require(try_publish(slot, constant, GetTickCount64()) == Result::invalid, "accepted implicit depth");
    constant.live_depth = false;
    constant.aux = aux;
    require(try_publish(slot, constant, GetTickCount64()) == Result::invalid, "ignored explicit plane");
    constant.aux = {};
    require(try_publish(slot, constant, GetTickCount64()) == Result::published, "opaque publish");
    wake.notify(slot);
    wait_for([&] { return writable(slot); });
    require(slot.aux[0] == 0x8b && slot.aux[aux_bytes-1] == 0x8b, "rewrote implicit plane");
    aux.back() = 0x11;
    require(try_publish(slot, second, GetTickCount64()) == Result::published, "changed mask");
    wake.notify(slot);
    wait_for([&] { return writable(slot); });
    wake.close(slot);
    require(!slot.opaque_seq && Atomic(slot.header.ack).load() == 8, "stale marker or wrong ACK");
}
} // namespace

int wmain(int argc, wchar_t** argv) {
    try {
        const bool testing = argc == 3 && std::wstring_view(argv[1]) == L"--interop";
        require(testing || (argc == 4 && std::wstring_view(argv[1]) == L"--probe"),
                "usage: pvr1-probe --probe <mapping> <hevc-file> | --interop <mapping>");
        pvr1::ProducerMapping mapping(argv[2]);
        // The probe models the receipt path only. No SteamVR runtime is used.
        auto& slot = mapping.slot();
        if (testing || Atomic(slot.request.tag).load(std::memory_order_acquire) != 0) {
            const auto request = requested_optics(slot);
            require(request.has_value(), "invalid stereo projection");
            require(report_optics(slot, *request, GetCurrentProcessId()), "projection receipt");
            require(!report_optics(slot, *request, GetCurrentProcessId()), "projection changed");
        }
        if (testing) {
            bool refused = false;
            try { pvr1::ProducerMapping duplicate(argv[2]); }
            catch (const std::system_error& e) { refused = e.code().value() == ERROR_ALREADY_EXISTS; }
            require(refused, "second producer accepted");
            interop(mapping.slot());
        } else {
            probe(mapping.slot(), argv[3]);
        }
        return 0;
    } catch (const std::exception& err) {
        std::cerr << "pvr1-probe: " << err.what() << '\n';
        return 1;
    }
}
