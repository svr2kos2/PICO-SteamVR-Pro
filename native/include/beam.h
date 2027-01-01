#pragma once

// Shared by the OpenVR server driver and the dashboard client. A zero
// matrix means the controller is managed but does not own a physical ray.
namespace psvrp::beam {
inline constexpr auto width=static_cast<vr::ETrackedDeviceProperty>(10741);
inline constexpr auto tip=static_cast<vr::ETrackedDeviceProperty>(10742);
}
