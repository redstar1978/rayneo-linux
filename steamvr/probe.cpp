// Test ohne SteamVR: laedt den Treiber mit nachgebauter Gegenstelle und schickt ihm eine Kopflage.
#include "openvr_driver.h"
#include <arpa/inet.h>
#include <cassert>
#include <cstdio>
#include <cstring>
#include <dlfcn.h>
#include <thread>
#include <atomic>
#include <unistd.h>
using namespace vr;

struct Props : IVRProperties {
    ETrackedPropertyError ReadPropertyBatch(PropertyContainerHandle_t, PropertyRead_t *, uint32_t) override { return TrackedProp_Success; }
    ETrackedPropertyError WritePropertyBatch(PropertyContainerHandle_t, PropertyWrite_t *, uint32_t) override { return TrackedProp_Success; }
    const char *GetPropErrorNameFromEnum(ETrackedPropertyError) override { return ""; }
    PropertyContainerHandle_t TrackedDeviceToPropertyContainer(TrackedDeviceIndex_t) override { return 1; }
};
struct Logger : IVRDriverLog {
    void Log(const char *t) override { puts(t); }
};
struct Host : IVRServerDriverHost {
    ITrackedDeviceServerDriver *device = nullptr;
    std::atomic<int> valid{0}, invalid{0};
    std::atomic<double> qy{0};
    bool TrackedDeviceAdded(const char *, ETrackedDeviceClass c, ITrackedDeviceServerDriver *d) override {
        assert(c == TrackedDeviceClass_HMD);
        device = d;
        return true;
    }
    void TrackedDevicePoseUpdated(uint32_t, const DriverPose_t &p, uint32_t) override {
        if (p.poseIsValid) { qy = p.qRotation.y; valid++; } else invalid++;
    }
    void VsyncEvent(double) override {}
    void VendorSpecificEvent(uint32_t, EVREventType, const VREvent_Data_t &, double) override {}
    bool IsExiting() override { return false; }
    bool PollNextEvent(VREvent_t *, uint32_t) override { return false; }
    void GetRawTrackedDevicePoses(float, TrackedDevicePose_t *, uint32_t) override {}
    void RequestRestart(const char *, const char *, const char *, const char *) override {}
    uint32_t GetFrameTimings(Compositor_FrameTiming *, uint32_t) override { return 0; }
    void SetDisplayEyeToHead(uint32_t, const HmdMatrix34_t &, const HmdMatrix34_t &) override {}
    void SetDisplayProjectionRaw(uint32_t, const HmdRect2_t &, const HmdRect2_t &) override {}
    void SetRecommendedRenderTargetSize(uint32_t, uint32_t, uint32_t) override {}
};
struct Context : IVRDriverContext {
    Props props; Logger log; Host host;
    void *GetGenericInterface(const char *n, EVRInitError *e) override {
        if (e) *e = VRInitError_None;
        if (!strcmp(n, IVRProperties_Version)) return static_cast<IVRProperties *>(&props);
        if (!strcmp(n, IVRDriverLog_Version)) return static_cast<IVRDriverLog *>(&log);
        if (!strcmp(n, IVRServerDriverHost_Version)) return static_cast<IVRServerDriverHost *>(&host);
        return &props;
    }
    DriverHandle_t GetDriverHandle() override { return 1; }
};

int main(int argc, char **argv) {
    assert(argc == 2);
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { puts(dlerror()); return 1; }
    auto factory = reinterpret_cast<void *(*)(const char *, int *)>(dlsym(lib, "HmdDriverFactory"));
    auto *p = static_cast<IServerTrackedDeviceProvider *>(factory(IServerTrackedDeviceProvider_Version, nullptr));
    Context c;
    assert(p->Init(&c) == VRInitError_Init_HmdNotFound); // keine Sitzung
    p->Cleanup();

    std::atomic<bool> run{true};
    std::thread sender([&] {
        int fd = socket(AF_INET, SOCK_DGRAM, 0);
        sockaddr_in a{};
        a.sin_family = AF_INET;
        a.sin_port = htons(47833);
        a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        struct { char m[4]; float q[4], w[3]; int32_t x, y; } d{{'R', 'N', 'V', '1'}, {0.8f, 0, 0.6f, 0}, {}, 1920, 7};
        while (run) { sendto(fd, &d, sizeof d, 0, (sockaddr *)&a, sizeof a); usleep(4000); }
        close(fd);
    });
    assert(p->Init(&c) == VRInitError_None && c.host.device);
    assert(c.host.device->Activate(0) == VRInitError_None);
    usleep(300000);
    auto *display = static_cast<IVRDisplayComponent *>(c.host.device->GetComponent(IVRDisplayComponent_Version));
    int32_t x, y; uint32_t w, h;
    display->GetWindowBounds(&x, &y, &w, &h);
    assert(x == 1920 && y == 7 && w == 3840 && h == 1080);
    assert(c.host.valid > 30 && c.host.qy > 0.59);
    run = false;
    sender.join();
    usleep(500000);
    assert(c.host.invalid > 0); // Sitzung weg: Lage ungueltig
    c.host.device->Deactivate();
    p->Cleanup();
    puts("VR-Treiber in Ordnung");
}
