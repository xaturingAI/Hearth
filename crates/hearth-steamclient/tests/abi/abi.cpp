// ABI test: a real C++ caller (clang++, Itanium C++ ABI, x86-64 SysV) loads
// Hearth's steamclient.so like Proton's lsteamclient does and calls its
// objects through C++ virtual calls. Every return kind is checked: int8,
// uint32, const char *, CSteamID (8-byte struct by value), float,
// InputAnalogActionData_t (packed 13 bytes, RAX:RDX), InputDigitalActionData_t,
// InputMotionData_t and SteamIPAddress_t (through memory, hidden pointer
// before `this`), and slots after a virtual destructor.
// Usage: abi <libhearth_steamclient.so> <appid> <steam_id>   (exit 0 = pass)
#include "steam_ifaces.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures = 0;
#define CHECK(cond, ...) do { if (!(cond)) { failures++; fprintf(stderr, "FAIL %s:%d: ", __FILE__, __LINE__); fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); } } while (0)

template <typename T> static bool all_zero(const T &v) {
    const unsigned char *p = reinterpret_cast<const unsigned char *>(&v);
    for (size_t i = 0; i < sizeof(T); i++) if (p[i]) return false;
    return true;
}
static uint64_t sid(CSteamID c) { uint64_t v; memcpy(&v, &c, 8); return v; }
// Keeps a non-zero float in flight before a float call, so a stub that
// returned in RAX instead of XMM0 would show.
static volatile float noise = 7.25f;

int main(int argc, char **argv) {
    static_assert(sizeof(InputAnalogActionData_t) == 13, "packed analog");
    static_assert(sizeof(InputDigitalActionData_t) == 2, "digital");
    static_assert(sizeof(InputMotionData_t) == 40, "motion");
    static_assert(sizeof(SteamIPAddress_t) == 20, "ip");
    if (argc != 4) return 2;
    uint32_t appid = (uint32_t)strtoul(argv[2], 0, 10);
    uint64_t steam_id = strtoull(argv[3], 0, 10);
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { fprintf(stderr, "dlopen: %s\n", dlerror()); return 3; }
    typedef void *(*create_t)(const char *, int *);
    create_t create = (create_t)dlsym(lib, "CreateInterface");
    if (!create) return 4;
    int rc = -1;

    // The bridge's start-up path.
    auto *client = (u_ISteamClient_SteamClient017 *)create("SteamClient017", &rc);
    CHECK(client && rc == 0, "SteamClient017 rc=%d", rc);
    if (!client) return 5;
    int32_t pipe = client->CreateSteamPipe();
    int32_t user = client->ConnectToGlobalUser(pipe);
    CHECK(pipe == 1 && user == 1, "pipe=%d user=%d", pipe, user);
    auto *utils = (u_ISteamUtils_SteamUtils009 *)client->GetISteamUtils(pipe, "SteamUtils009");
    CHECK(utils, "utils");
    CHECK(utils->GetAppID() == appid, "GetAppID=%u", utils->GetAppID());
    CHECK(strcmp(utils->GetIPCountry(), "US") == 0, "country=%s", utils->GetIPCountry());
    CHECK(strcmp(utils->GetSteamUILanguage(), "english") == 0, "language");
    auto *apps = (u_ISteamApps_STEAMAPPS_INTERFACE_VERSION008 *)client->GetISteamApps(user, pipe, "STEAMAPPS_INTERFACE_VERSION008");
    CHECK(apps, "apps");
    CHECK(apps->BIsSubscribed() == 1, "BIsSubscribed");
    CHECK(apps->BIsSubscribedApp(appid) == 1, "BIsSubscribedApp(own)");
    CHECK(apps->BIsSubscribedApp(440) == 0, "BIsSubscribedApp(440)");
    CHECK(apps->BIsAppInstalled(1826330) == 0, "EAC runtime installed?");
    CHECK(sid(apps->GetAppOwner()) == steam_id, "GetAppOwner");
    char dir[256];
    memset(dir, 'x', sizeof dir);
    uint32_t n = apps->GetAppInstallDir(appid, dir, sizeof dir);
    CHECK(n == strlen("/games/Abi Test") && strcmp(dir, "/games/Abi Test") == 0, "GetAppInstallDir n=%u dir=%.40s", n, dir);
    CHECK(client->GetISteamApps(user, pipe, "SteamUser021") == 0, "apps getter handed out a user interface");
    auto *su = (u_ISteamUser_SteamUser021 *)client->GetISteamUser(user, pipe, "SteamUser021");
    CHECK(su, "user");
    CHECK(sid(su->GetSteamID()) == steam_id, "GetSteamID");
    CHECK(su->BLoggedOn() == 0, "BLoggedOn");
    CHECK(su->GetHSteamUser() == 1, "GetHSteamUser");

    // Stubs of every return kind, called the C++ way.
    auto *input = (u_ISteamInput_SteamInput006 *)create("SteamInput006", &rc);
    CHECK(input, "input");
    InputAnalogActionData_t a; memset(&a, 0xAA, sizeof a);
    a = input->GetAnalogActionData(1, 2);
    CHECK(all_zero(a), "analog not zero");
    InputDigitalActionData_t d; memset(&d, 0xAA, sizeof d);
    d = input->GetDigitalActionData(1, 2);
    CHECK(all_zero(d), "digital not zero");
    InputMotionData_t m; memset(&m, 0xAA, sizeof m);
    m = input->GetMotionData(3);
    CHECK(all_zero(m), "motion not zero");
    auto *gs = (u_ISteamGameServer_SteamGameServer015 *)create("SteamGameServer015", &rc);
    CHECK(gs, "gameserver");
    SteamIPAddress_t ip; memset(&ip, 0xAA, sizeof ip);
    ip = gs->GetPublicIP();
    CHECK(all_zero(ip), "ip not zero");
    auto *music = (u_ISteamMusic_STEAMMUSIC_INTERFACE_VERSION001 *)create("STEAMMUSIC_INTERFACE_VERSION001", &rc);
    CHECK(music, "music");
    float f = noise * 3.0f;
    f = music->GetVolume();
    CHECK(f == 0.0f, "GetVolume=%f", f);
    // After a virtual destructor (first declaration / 26th declaration).
    auto *html = (u_ISteamHTMLSurface_STEAMHTMLSURFACE_INTERFACE_VERSION_005 *)create("STEAMHTMLSURFACE_INTERFACE_VERSION_005", &rc);
    CHECK(html, "html");
    CHECK(html->Init() == 0, "html Init");
    auto *nu = (u_ISteamNetworkingUtils_SteamNetworkingUtils004 *)create("SteamNetworkingUtils004", &rc);
    CHECK(nu, "netutils");
    CHECK(nu->SteamNetworkingIdentity_ParseString(0, 0) == 0, "ParseString");
    CHECK(nu->GetLocalTimestamp() == 0, "GetLocalTimestamp");
    // Everything still consistent after the calls above.
    CHECK(utils->GetAppID() == appid, "GetAppID after");
    CHECK(client->BReleaseSteamPipe(pipe) == 1, "BReleaseSteamPipe");
    if (failures) { fprintf(stderr, "%d failure(s)\n", failures); return 1; }
    puts("abi ok");
    return 0;
}
