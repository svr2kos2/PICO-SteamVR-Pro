#pragma once
// All poses use column vectors, metres and a
// right-handed frame. A * B maps a point through B first, then A.
#include <algorithm>
#include <array>
#include <cmath>
#include <numbers>
#include <stdexcept>
#include <string>
#include <vector>

namespace psvrp::alignment {
// Only transport/timing errors or observed motion can be retried by the
// owner of an automatic restore. Conflicting transforms are never transient.
struct TransientSample : std::runtime_error {
    using std::runtime_error::runtime_error;
};
using Matrix=std::array<std::array<double,4>,3>;
constexpr Matrix identity{{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};

inline Matrix compose(const Matrix& a,const Matrix& b) {
    Matrix c{};
    for (int i=0;i<3;++i) {
        for (int j=0;j<4;++j)
            for (int k=0;k<3;++k) c[i][j]+=a[i][k]*b[k][j];
        c[i][3]+=a[i][3];
    }
    return c;
}

inline Matrix inverse(const Matrix& a) {
    Matrix b{};
    for (int i=0;i<3;++i) for (int j=0;j<3;++j) {
        b[i][j]=a[j][i];
        b[i][3]-=a[j][i]*a[j][3];
    }
    return b;
}

inline void requireRigid(const Matrix& m) {
    for (auto& row:m) for (auto v:row)
        if (!std::isfinite(v)) throw std::runtime_error("non-finite pose");
    // Norms plus cyclic cross products also reject reflections.
    for (int i=0;i<3;++i) {
        auto &a=m[i], &b=m[(i+1)%3], &c=m[(i+2)%3];
        if (std::abs(a[0]*a[0]+a[1]*a[1]+a[2]*a[2]-1)>1e-4 || std::abs(a[3])>10000)
            throw std::runtime_error("invalid pose or non-unit scale");
        for (int j=0;j<3;++j) {
            const int x=(j+1)%3,y=(j+2)%3;
            if (std::abs(a[x]*b[y]-a[y]*b[x]-c[j])>1e-4)
                throw std::runtime_error("pose includes reflection or shear");
        }
    }
}

inline Matrix fromPose(const double (&pose)[7]) {
    const auto [tx,ty,tz,w,x,y,z]=pose;
    const double norm=w*w+x*x+y*y+z*z;
    if (!(std::abs(norm-1)<.001)) throw std::runtime_error("invalid upstream rotation");
    const double s=2/norm;
    Matrix m{{
        {1-s*(y*y+z*z),s*(x*y-w*z),s*(x*z+w*y),tx},
        {s*(x*y+w*z),1-s*(x*x+z*z),s*(y*z-w*x),ty},
        {s*(x*z-w*y),s*(y*z+w*x),1-s*(x*x+y*y),tz}
    }};
    requireRigid(m);
    return m;
}

inline double metres(const Matrix& a,const Matrix& b) {
    return std::hypot(a[0][3]-b[0][3],a[1][3]-b[1][3],a[2][3]-b[2][3]);
}

inline double degrees(const Matrix& a,const Matrix& b) {
    const auto d=compose(a,inverse(b));
    // atan2 remains well-conditioned around zero, even with float inputs.
    const double sin2=std::hypot(d[2][1]-d[1][2],d[0][2]-d[2][0],d[1][0]-d[0][1]);
    return std::atan2(sin2,d[0][0]+d[1][1]+d[2][2]-1)*180/std::numbers::pi;
}

inline bool closePose(const Matrix& a,const Matrix& b,double distance=.005,double angle=.4) {
    return metres(a,b)<=distance && degrees(a,b)<=angle;
}

struct Observation {
    std::string serial;
    Matrix upstream; // worldFromDriver * body * driverFromHead
    Matrix effective; // PICO session coordinates, Standing removed
};

// The standalone diagnostic additionally asks for an immobile headset.
// The agent verifies the headset against Standing on every sampled frame
// and allows ordinary head movement between such observations.
enum class HeadMotion { Stationary, Tracked };

struct Frame {
    Matrix standingFromPico,head;
    std::vector<Observation> devices; // real controllers and generic trackers only
    void validateInputs() const {
        requireRigid(standingFromPico);
        requireRigid(head);
        for (const auto& d:devices) {
            requireRigid(d.upstream);
            requireRigid(d.effective);
            if (d.serial.empty() || std::count_if(devices.begin(),devices.end(),[&](auto& other){
                return d.serial==other.serial;
            })!=1) throw std::runtime_error("missing or duplicate device serial");
        }
    }
    void validate(const Matrix& standingHead) const {
        validateInputs();
        requireRigid(standingHead);
        if (!closePose(compose(standingFromPico,head),standingHead,.009,.7))
            throw std::runtime_error("HMD does not match Standing, check reference and head motion");
    }
    const Observation* findDevice(const Observation& d) const {
        for (const auto& other:devices) if (d.serial==other.serial) return &other;
        return nullptr;
    }
    const Observation& sameDevice(const Observation& d) const {
        if (const auto* match=findDevice(d)) return *match;
        throw std::runtime_error("device identity changed");
    }
    void checkReference(const Frame& next,HeadMotion motion=HeadMotion::Stationary) const {
        if (!closePose(standingFromPico,next.standingFromPico,.0005,.03))
            throw std::runtime_error("Standing changed during comparison");
        if (motion==HeadMotion::Stationary && !closePose(head,next.head,.015,1.0))
            throw std::runtime_error("HMD moved or reference changed");
        if (devices.size()!=next.devices.size()) throw std::runtime_error("device set changed");
        for (const auto& d:devices) (void)next.sameDevice(d);
    }
    void checkStatic(const Frame& next,HeadMotion motion=HeadMotion::Stationary) const {
        checkReference(next,motion);
        for (const auto& d:devices) {
            const auto& e=next.sameDevice(d);
            if (!closePose(d.upstream,e.upstream) && !closePose(d.effective,e.effective))
                throw TransientSample("device moving");
            if (!closePose(d.upstream,e.upstream) || !closePose(d.effective,e.effective))
                throw std::runtime_error("device moved or offset is changing");
        }
    }
};

inline Matrix delta(const Observation& d) { return compose(d.effective,inverse(d.upstream)); }

inline bool identityOrigin(const Matrix& pose) { return closePose(pose,identity,.001,.05); }
inline void requireOriginOffset(const Matrix& pose,bool baseline) {
    requireRigid(pose);
    if (identityOrigin(pose)!=baseline)
        throw std::runtime_error(baseline ? "基线仍有外部偏移" :
            "临时原点没有收到校准偏移。请保持 Space Calibrator 运行，确认静态校准已应用到整个 Lighthouse 系统后重试。");
}

// A fixed origin by itself cannot expose a scale. Verify a known local
// displacement and the return to the origin before accepting its transform.
inline void validateOrigin(const Matrix& origin,const Matrix& shifted,const Matrix& back,bool baseline) {
    requireOriginOffset(origin,baseline);
    requireRigid(shifted);
    requireRigid(back);
    auto unit=identity;
    unit[0][3]=.5;
    if (!closePose(compose(inverse(origin),shifted),unit,.0005,.03) || !closePose(back,origin,.0005,.03))
        throw std::runtime_error("原点复核失败，请将外部缩放设为 1，并关闭持续校准后重试");
}
} // namespace psvrp::alignment
