// Kleiner SteamVR-Treiber fuer die RayNeo-Brille.
// Er spricht nicht selbst mit der Brille: Die laufende Sitzung `rayneo vr` rechnet die Kopflage aus
// und schickt sie per UDP an 127.0.0.1. Ohne laufende Sitzung meldet sich der Treiber ab,
// damit er andere VR-Brillen nicht stoert.
#include "openvr_driver.h"
#include <arpa/inet.h>
#include <atomic>
#include <cmath>
#include <cstring>
#include <mutex>
#include <sys/socket.h>
#include <thread>
#include <unistd.h>

namespace {

constexpr uint16_t PORT = 47833;
constexpr uint32_t WIDTH = 3840, HEIGHT = 1080;

// Gleicher Aufbau wie in src/space.rs (vr_packet), little endian
struct Packet {
    char magic[4]; // "RNV1"
    float q[4];    // w x y z
    float omega[3]; // rad/s im Raum
    int32_t x, y;  // Lage der Brille auf dem Desktop
};
static_assert(sizeof(Packet) == 40);

class Receiver {
public:
    bool open() {
        fd_ = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
        if (fd_ < 0) return false;
        sockaddr_in a{};
        a.sin_family = AF_INET;
        a.sin_port = htons(PORT);
        a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        timeval t{0, 200000};
        setsockopt(fd_, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
        return bind(fd_, reinterpret_cast<sockaddr *>(&a), sizeof a) == 0;
    }
    bool next(Packet &p) {
        Packet n;
        if (recv(fd_, &n, sizeof n, MSG_TRUNC) != sizeof n || memcmp(n.magic, "RNV1", 4) != 0) return false;
        for (float f : n.q)
            if (!std::isfinite(f)) return false;
        for (float f : n.omega)
            if (!std::isfinite(f)) return false;
        p = n;
        return true;
    }
    void close() {
        if (fd_ >= 0) ::close(fd_);
        fd_ = -1;
    }

private:
    int fd_ = -1;
};

class Headset : public vr::ITrackedDeviceServerDriver, public vr::IVRDisplayComponent {
public:
    Receiver receiver;
    Packet packet{};

    vr::EVRInitError Activate(uint32_t id) override {
        id_ = id;
        auto *props = vr::VRProperties();
        auto c = props->TrackedDeviceToPropertyContainer(id);
        props->SetStringProperty(c, vr::Prop_ModelNumber_String, "RayNeo Air 4 Pro");
        props->SetStringProperty(c, vr::Prop_ManufacturerName_String, "RayNeo");
        props->SetFloatProperty(c, vr::Prop_UserIpdMeters_Float, 0.063f);
        props->SetFloatProperty(c, vr::Prop_UserHeadToEyeDepthMeters_Float, 0.0f);
        props->SetFloatProperty(c, vr::Prop_DisplayFrequency_Float, 60.0f);
        props->SetFloatProperty(c, vr::Prop_SecondsFromVsyncToPhotons_Float, 0.02f);
        props->SetUint64Property(c, vr::Prop_CurrentUniverseId_Uint64, 2);
        props->SetBoolProperty(c, vr::Prop_IsOnDesktop_Bool, true);
        run_ = true;
        thread_ = std::thread([this] { loop(); });
        return vr::VRInitError_None;
    }
    void Deactivate() override { stop(); }
    void EnterStandby() override {}
    void *GetComponent(const char *name) override {
        return strcmp(name, vr::IVRDisplayComponent_Version) == 0 ? static_cast<vr::IVRDisplayComponent *>(this) : nullptr;
    }
    void DebugRequest(const char *, char *out, uint32_t size) override {
        if (size) out[0] = 0;
    }
    vr::DriverPose_t GetPose() override {
        std::lock_guard<std::mutex> lock(mutex_);
        return pose(packet, true);
    }

    void GetWindowBounds(int32_t *x, int32_t *y, uint32_t *w, uint32_t *h) override {
        *x = packet_x_;
        *y = packet_y_;
        *w = WIDTH;
        *h = HEIGHT;
    }
    bool IsDisplayOnDesktop() override { return true; }
    bool IsDisplayRealDisplay() override { return true; }
    void GetRecommendedRenderTargetSize(uint32_t *w, uint32_t *h) override {
        *w = WIDTH / 2;
        *h = HEIGHT;
    }
    void GetEyeOutputViewport(vr::EVREye eye, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h) override {
        *x = eye == vr::Eye_Left ? 0 : WIDTH / 2;
        *y = 0;
        *w = WIDTH / 2;
        *h = HEIGHT;
    }
    void GetProjectionRaw(vr::EVREye, float *l, float *r, float *t, float *b) override {
        // 46 Grad Bilddiagonale, 16:9
        const float d = std::tan(23.0f * 3.14159265f / 180.0f) / std::sqrt(16.0f * 16 + 9 * 9);
        *l = -16 * d;
        *r = 16 * d;
        *t = -9 * d;
        *b = 9 * d;
    }
    vr::DistortionCoordinates_t ComputeDistortion(vr::EVREye, float u, float v) override { return {{u, v}, {u, v}, {u, v}}; }
    bool ComputeInverseDistortion(vr::HmdVector2_t *, vr::EVREye, uint32_t, float, float) override { return false; }

    void place() {
        packet_x_ = packet.x;
        packet_y_ = packet.y;
    }
    void stop() {
        run_ = false;
        if (thread_.joinable()) thread_.join();
        id_ = vr::k_unTrackedDeviceIndexInvalid;
    }

private:
    static vr::DriverPose_t pose(const Packet &p, bool ok) {
        vr::DriverPose_t d{};
        d.qWorldFromDriverRotation.w = d.qDriverFromHeadRotation.w = 1;
        d.qRotation = {p.q[0], p.q[1], p.q[2], p.q[3]};
        d.vecPosition[1] = 1.2; // Augenhoehe im Sitzen; seitliche Bewegung misst die Brille nicht
        for (int i = 0; i < 3; i++) d.vecAngularVelocity[i] = p.omega[i];
        d.poseIsValid = ok;
        d.deviceIsConnected = true;
        d.shouldApplyHeadModel = true;
        d.result = ok ? vr::TrackingResult_Running_OK : vr::TrackingResult_Running_OutOfRange;
        return d;
    }
    void loop() {
        while (run_) {
            Packet p;
            bool ok = receiver.next(p);
            vr::DriverPose_t d;
            {
                std::lock_guard<std::mutex> lock(mutex_);
                if (ok) packet = p;
                d = pose(packet, ok);
            }
            vr::VRServerDriverHost()->TrackedDevicePoseUpdated(id_, d, sizeof d);
        }
    }

    std::atomic<uint32_t> id_{vr::k_unTrackedDeviceIndexInvalid};
    std::atomic<bool> run_{false};
    std::thread thread_;
    std::mutex mutex_;
    int32_t packet_x_ = 0, packet_y_ = 0;
};

class Provider : public vr::IServerTrackedDeviceProvider {
public:
    vr::EVRInitError Init(vr::IVRDriverContext *context) override {
        VR_INIT_SERVER_DRIVER_CONTEXT(context);
        bool found = headset_.receiver.open();
        for (int i = 0; found && !headset_.receiver.next(headset_.packet); i++) found = i < 10;
        if (!found) {
            vr::VRDriverLog()->Log("rayneo: keine laufende Sitzung (rayneo vr)");
            headset_.receiver.close();
            return vr::VRInitError_Init_HmdNotFound;
        }
        headset_.place();
        return vr::VRServerDriverHost()->TrackedDeviceAdded("RAYNEO-AIR", vr::TrackedDeviceClass_HMD, &headset_)
                   ? vr::VRInitError_None
                   : vr::VRInitError_Driver_Unknown;
    }
    void Cleanup() override {
        headset_.stop();
        headset_.receiver.close();
        VR_CLEANUP_SERVER_DRIVER_CONTEXT();
    }
    const char *const *GetInterfaceVersions() override { return vr::k_InterfaceVersions; }
    void RunFrame() override {
        vr::VREvent_t e;
        while (vr::VRServerDriverHost()->PollNextEvent(&e, sizeof e)) {
        }
    }
    bool ShouldBlockStandbyMode() override { return false; }
    void EnterStandby() override {}
    void LeaveStandby() override {}

private:
    Headset headset_;
};

Provider provider;

} // namespace

extern "C" __attribute__((visibility("default"))) void *HmdDriverFactory(const char *name, int *error) {
    if (strcmp(name, vr::IServerTrackedDeviceProvider_Version) == 0) return &provider;
    if (error) *error = vr::VRInitError_Init_InterfaceNotFound;
    return nullptr;
}
