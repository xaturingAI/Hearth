// ABI test: a real C++ caller (clang++, Itanium C++ ABI, x86-64 SysV) loads
// Hearth's steamclient.so like Proton's lsteamclient does and calls its
// objects through C++ virtual calls. Every return kind is checked: int8,
// uint32, const char *, CSteamID (8-byte struct by value), float,
// InputAnalogActionData_t (packed 13 bytes, RAX:RDX), InputDigitalActionData_t,
// InputMotionData_t and SteamIPAddress_t (through memory, hidden pointer
// before `this`), and slots after a virtual destructor.
// With a live link (4th argument "link"): RequestCurrentStats, stats and
// achievements through virtual calls (a float argument in XMM0 included),
// StoreStats, RequestUserStats, and the callbacks / call results read
// through Proton's own struct declarations.
// Usage: abi <libhearth_steamclient.so> <appid> <steam_id> [link]   (exit 0 = pass)
#include "steam_ifaces.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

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
    static_assert(sizeof(UserStatsReceived_t_102x) == 24, "stats received");
    static_assert(sizeof(UserStatsStored_t) == 16, "stats stored");
    static_assert(sizeof(UserAchievementStored_t) == 152, "achievement stored");
    static_assert(sizeof(SteamAPICallCompleted_t_137) == 16, "call completed");
    static_assert(sizeof(u64_CallbackMsg_t) == 24, "callback msg");
    if (argc != 4 && argc != 5) return 2;
    bool link = argc == 5 && strcmp(argv[4], "link") == 0;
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
    CHECK(su->BLoggedOn() == (link ? 1 : 0), "BLoggedOn=%d link=%d", su->BLoggedOn(), link);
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
    if (link) {
        typedef bool (*bget_t)(int32_t, u64_CallbackMsg_t *, int32_t *);
        typedef bool (*bfree_t)(int32_t);
        typedef bool (*result_t)(int32_t, uint64_t, void *, int, int, uint8_t *);
        bget_t bget = (bget_t)dlsym(lib, "Steam_BGetCallback");
        bfree_t bfree = (bfree_t)dlsym(lib, "Steam_FreeLastCallback");
        result_t result = (result_t)dlsym(lib, "Steam_GetAPICallResult");
        CHECK(bget && bfree && result, "callback exports");
        // Waits up to 5 s for callback `id`; copies its bytes into `out`.
        auto wait_cb = [&](int id, void *out, int size) -> bool {
            for (int i = 0; i < 500; i++) {
                u64_CallbackMsg_t m; memset(&m, 0xAA, sizeof m);
                if (bget(pipe, &m, 0)) {
                    bool hit = m.m_iCallback == id;
                    if (hit) {
                        CHECK(m.m_cubParam == size, "callback %d size %d, want %d", id, m.m_cubParam, size);
                        CHECK(m.m_hSteamUser == 1, "callback user %d", m.m_hSteamUser);
                        memcpy(out, m.m_pubParam, size < m.m_cubParam ? size : m.m_cubParam);
                    }
                    bfree(pipe);
                    if (hit) return true;
                    continue;
                }
                struct timespec ts = {0, 10 * 1000 * 1000};
                nanosleep(&ts, 0);
            }
            return false;
        };
        auto *fr = (u_ISteamFriends_first *)client->GetISteamFriends(user, pipe, "SteamFriends015");
        CHECK(fr && strcmp(fr->GetPersonaName(), "Abi Tester") == 0, "GetPersonaName");
        auto *st = (u_ISteamUserStats_STEAMUSERSTATS_INTERFACE_VERSION012 *)client->GetISteamUserStats(user, pipe, "STEAMUSERSTATS_INTERFACE_VERSION012");
        CHECK(st, "userstats");
        CHECK(st->RequestCurrentStats() == 1, "RequestCurrentStats");
        UserStatsReceived_t_102x rec; memset(&rec, 0xAA, sizeof rec);
        CHECK(wait_cb(1101, &rec, sizeof rec), "no UserStatsReceived_t");
        CHECK(rec.m_nGameID == appid && rec.m_eResult == 1 && sid(rec.m_steamIDUser) == steam_id, "UserStatsReceived game=%llu result=%u", (unsigned long long)rec.m_nGameID, rec.m_eResult);
        int32_t deaths = -1; float playtime = -1.0f;
        CHECK(st->GetStat("DEATHS", &deaths) == 1 && deaths == 5, "GetStat int %d", deaths);
        CHECK(st->GetStat("PLAYTIME", &playtime) == 1 && playtime == 1.5f, "GetStat float %f", playtime);
        CHECK(st->SetStat("PLAYTIME", noise * 0.0f + 2.75f) == 1, "SetStat float");
        CHECK(st->GetStat("PLAYTIME", &playtime) == 1 && playtime == 2.75f, "float argument arrived as %f", playtime);
        CHECK(st->SetStat("DEATHS", 2.0f) == 0, "float set on an int stat");
        int8_t got = -1; uint32_t when = 1;
        CHECK(st->GetAchievementAndUnlockTime("ACH_START", &got, &when) == 1 && got == 1 && when == 1700000000u, "ACH_START %d %u", got, when);
        CHECK(st->GetAchievement("ACH_END", &got) == 1 && got == 0, "ACH_END locked");
        CHECK(st->GetNumAchievements() == 2, "GetNumAchievements");
        CHECK(strcmp(st->GetAchievementName(1), "ACH_END") == 0, "GetAchievementName");
        CHECK(strcmp(st->GetAchievementDisplayAttribute("ACH_END", "hidden"), "1") == 0, "hidden attribute");
        CHECK(strcmp(st->GetAchievementDisplayAttribute("ACH_END", "name"), "End") == 0, "name attribute");
        CHECK(st->SetAchievement("ACH_END") == 1, "SetAchievement");
        CHECK(st->StoreStats() == 1, "StoreStats");
        UserStatsStored_t sto; memset(&sto, 0xAA, sizeof sto);
        CHECK(wait_cb(1102, &sto, sizeof sto), "no UserStatsStored_t");
        CHECK(sto.m_nGameID == appid && sto.m_eResult == 1, "UserStatsStored result=%u", sto.m_eResult);
        UserAchievementStored_t ach; memset(&ach, 0xAA, sizeof ach);
        CHECK(wait_cb(1103, &ach, sizeof ach), "no UserAchievementStored_t");
        CHECK(ach.m_nGameID == appid && strcmp(ach.m_rgchAchievementName, "ACH_END") == 0 && ach.m_nCurProgress == 0 && ach.m_nMaxProgress == 0, "UserAchievementStored %s", ach.m_rgchAchievementName);
        CSteamID me; memcpy(&me, &steam_id, 8);
        uint64_t call = st->RequestUserStats(me);
        CHECK(call != 0, "RequestUserStats handle");
        SteamAPICallCompleted_t_137 done; memset(&done, 0xAA, sizeof done);
        CHECK(wait_cb(703, &done, sizeof done), "no SteamAPICallCompleted_t");
        CHECK(done.m_hAsyncCall == call && done.m_iCallback == 1101 && done.m_cubParam == sizeof(UserStatsReceived_t_102x), "call completed %llu %d %u", (unsigned long long)done.m_hAsyncCall, done.m_iCallback, done.m_cubParam);
        int8_t failed8 = 1;
        CHECK(utils->IsAPICallCompleted(call, &failed8) == 1 && failed8 == 0, "IsAPICallCompleted");
        UserStatsReceived_t_102x r2; memset(&r2, 0xAA, sizeof r2);
        uint8_t failed = 1;
        CHECK(result(pipe, call, &r2, sizeof r2, 1101, &failed) && failed == 0, "Steam_GetAPICallResult");
        CHECK(r2.m_nGameID == appid && r2.m_eResult == 1 && sid(r2.m_steamIDUser) == steam_id, "call result");
        CHECK(!result(pipe, call, &r2, sizeof r2, 1101, &failed), "a call result handed out twice");
    }
    // Everything still consistent after the calls above.
    CHECK(utils->GetAppID() == appid, "GetAppID after");
    CHECK(client->BReleaseSteamPipe(pipe) == 1, "BReleaseSteamPipe");
    if (failures) { fprintf(stderr, "%d failure(s)\n", failures); return 1; }
    puts("abi ok");
    return 0;
}
