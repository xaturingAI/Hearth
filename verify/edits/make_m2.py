# Writes the milestone 2 planted-defect lists (verify/edits/m2-*.json).
import json, re
I="crates/hearth-steamclient/src/interfaces.rs"; SS="crates/hearth-steamclient/src/session.rs"; ST="crates/hearth-steamclient/src/stubs.rs"; L="crates/hearth-steamclient/src/lib.rs"; G="crates/hearth-steamclient/src/generated.rs"; LA="apps/hearth/src/launch.rs"
def e(f,find,rep,why): return {"file":f,"find":find,"replace":rep,"why":why}
gen=open(G).read()
k=gen.index('version: "SteamClient017"'); seg=gen[k:k+400]
l1=re.search(r'        Method \{ name: "CreateSteamPipe".*\n', seg).group(0); l2=re.search(r'        Method \{ name: "BReleaseSteamPipe".*\n', seg).group(0)
k2=gen.index('version: "STEAMAPPS_INTERFACE_VERSION008"'); end=gen.index('name: "GetAppOwner", ret: Int', k2)
owner=gen[k2:end+len('name: "GetAppOwner", ret: Int')]
sets={
"m2-tables-match":[
 e(G,'version: "SteamClient017", methods: &[\n'+l1+l2,'version: "SteamClient017", methods: &[\n'+l2+l1,'two SteamClient017 methods swapped'),
 e(G,owner,owner[:-3]+'Float','GetAppOwner return kind wrong'),
 e(G,'pub const METHOD_COUNT: usize = 6571;','pub const METHOD_COUNT: usize = 6570;','count wrong'),
],
"m2-stub-identity":[
 e('crates/hearth-steamclient/src/stubs.rs','    hit(I, S);\n    EMPTY.as_ptr()','    hit(I, S);\n    std::ptr::null()','text stub returns null'),
 e(ST,'crate::record("Call", Some(&format!("{}::{}", iface.version, iface.methods[s].name)));','crate::record("Call", Some(&format!("{}::{}", iface.version, iface.methods[0].name)));','logs the wrong method'),
 e(ST,'        unsafe { std::ptr::write_bytes(ret.cast::<u8>(), 0, N) };','        unsafe { std::ptr::write_bytes(ret.cast::<u8>(), 0, N + 1) };','struct overfilled by one'),
 e(ST,'        unsafe { std::ptr::write_bytes(ret.cast::<u8>(), 0, N) };','        let _ = N;','struct not filled'),
 e(ST,'    hit(I, S);\n    0.0\n','    hit(I, S);\n    1.0\n','float stub returns 1'),
 e(ST,'    Pair(0, 0)\n','    Pair(0, 1)\n','pair stub leaves RDX set'),
 e(ST,'crate::record("Call", Some(&format!("{}::{}", iface.version, iface.methods[s].name)));','crate::record("Call", Some(&format!("{}::{}", iface.family, iface.methods[s].name)));','logs family instead of version'),
],
"m2-vtable-swap":[
 e(I,'n.starts_with("DEPRECATED_GetISteam")) && s.ends_with(GET_UP) && s.starts_with("void ") => return','n.starts_with("DEPRECATED_GetISteam")) && s.starts_with("void ") => return','GetISteam with any args gets the 3-arg method'),
 e(I,'("ISteamApps", "GetAppOwner", "CSteamID()") | ("ISteamUser", "GetSteamID", "CSteamID()")','(_, "GetAppOwner", "CSteamID()") | (_, "GetSteamID", "CSteamID()")','game-server GetSteamID answered as the user'),
 e(I,'("ISteamApps", "GetAppInstallDir", "uint32_t(uint32_t, char *, uint32_t)") => {','("ISteamApps", "GetAppInstallDir", _) => {','old GetAppInstallDir signature swapped in'),
 e(I,'.unwrap_or(crate::generated::STUBS[i][s]))','.unwrap_or(crate::generated::STUBS[i][0]))','wrong stub in a slot'),
],
"m2-objects":[
 e(L,'        if !obj.is_null() && !return_code.is_null() {','        if !return_code.is_null() {','IFACE_OK with no object'),
 e(L,"        name.is_some_and(|n| interfaces::index_of(&n).is_some())","        name.is_some()",'every name known'),
 e(I,'    crate::generated::IFACES.iter().position(|i| i.version == version)','    crate::generated::IFACES.iter().position(|i| i.version.starts_with(version) || version.starts_with(i.version))','loose version match'),
 e(I,'    let addr = *map.entry(i).or_insert_with(|| {','    map.remove(&i);\n    let addr = *map.entry(i).or_insert_with(|| {','new object every call'),
],
"m2-ownership":[
 e(I,'        i8::from(session_static().is_some_and(|s| s.owns(s.appid)))','        i8::from(session_static().is_some())','BIsSubscribed yes whenever launched'),
 e(I,'        answer("ISteamApps::BIsSubscribedApp");\n        i8::from(owns(appid))','        answer("ISteamApps::BIsSubscribedApp");\n        i8::from(appid != 0)','BIsSubscribedApp yes for any app'),
 e(I,'    session_static().is_some_and(|s| s.owns(appid))','    session_static().is_some_and(|s| s.appid == appid)','running app counted as owned'),
 e(SS,'        appid != 0 && self.owned.contains(&appid)','        self.owned.contains(&appid) || appid == self.appid','session owns its own app regardless'),
 e(I,'s.appid == appid && s.owns(appid) && s.install_dir.is_some()','s.appid == appid && s.install_dir.is_some()','installed though not owned'),
 e(I,'        let Some(s) = session_static().filter(|s| s.appid == appid && s.owns(appid)) else {','        let Some(s) = session_static().filter(|s| s.appid == appid) else {','install dir though not owned'),
 e(I,'        if pipe == 1 && session_static().is_some() { 1 } else { 0 }','        if pipe == 1 { 1 } else { 0 }','user without a session'),
 e(I,'    if pipe != 1 || !(user == 0 || user == 1) {','    if pipe != 1 && user == 7 {','interfaces for any pipe/user'),
 e(I,'        session_static().map_or(0, |s| s.steam_id)','        session_static().map_or(76561197960265728, |s| s.steam_id)','made-up SteamID without a session'),
 e(I,'        if buf.is_null() || (len as usize) < bytes.len() {','        if buf.is_null() || (len as usize) < bytes.len() - 1 {','buffer overrun by one'),
],
"m2-session-strict":[
 e(SS,'"appid" => appid = Some(v.parse::<u32>().ok().filter(|a| *a != 0)?),','"appid" => appid = Some(v.parse::<u32>().ok()?),','appid 0 accepted'),
 e(SS,'for a in v.split(\',\').filter(|a| !a.is_empty()) {\n                        set.insert(a.parse::<u32>().ok().filter(|a| *a != 0)?);','for a in v.split(\',\').filter(|a| !a.is_empty()) {\n                        set.insert(a.parse::<u32>().ok()?);','owned 0 accepted'),
 e(SS,'                _ => return None,\n            }\n        }\n        Some(Session','                _ => {}\n            }\n        }\n        Some(Session','unknown keys accepted'),
 e(SS,'            if !seen.insert(k) {\n                return None;\n            }\n','            seen.insert(k);\n','duplicate keys accepted'),
 e(SS,'                        _ => return None,\n                    })','                        _ => false,\n                    })','bad online accepted'),
 e(SS,'            country: country?,','            country: country.unwrap_or_default(),','country optional'),
 e(SS,"            let (k, v) = line.split_once('=')?;","            let Some((k, v)) = line.split_once('=') else { continue };",'garbage lines skipped'),
],
"m2-hearth-session":[
 e(LA,'    let online = allowed.ok()?;','    let online = allowed.unwrap_or(false);','session after a refusal'),
 e(LA,'        owned: [appid].into(),\n        language','        owned: [appid, 440].into(),\n        language','extra app owned'),
 e(LA,'        build_id: 0,\n        online,\n        persona_name: None,','        build_id: 0,\n        online: true,\n        persona_name: None,','offline reported online'),
 e(LA,'.write(true).create_new(true).mode(0o600).open(path)?;','.write(true).create_new(true).mode(0o644).open(path)?;','session file readable by others'),
 e(LA,'impl Drop for SessionFile {\n    fn drop(&mut self) {\n        let _ = std::fs::remove_file(&self.path);','impl Drop for SessionFile {\n    fn drop(&mut self) {\n        let _ = &self.path;','file not removed'),
 e(LA,'    let online = check.await?;\n    let Some(target) = target else { return Ok(None) };\n    let s = make(online)?;','    let Some(target) = target else { return Ok(None) };\n    let s = make(true)?;\n    let _w = SessionFile::write(target, &s);\n    std::mem::forget(_w);\n    let online = check.await?;\n    let s = make(online)?;','written before the check'),
 e(LA,"    if dir.is_empty() || dir.contains(['\\n', '\\r', '\\0']) {","    if dir.is_empty() {",'line break in path accepted'),
],
"m2-runtime-dir":[
 e(LA,'    if !md.is_dir() || md.uid() != me || md.mode() & 0o077 != 0 {','    if !md.is_dir() || md.uid() != me || md.mode() & 0o007 != 0 {','group access allowed'),
 e(LA,'    let md = std::fs::symlink_metadata(dir)','    let md = std::fs::metadata(dir)','links followed'),
],
"m2-getter-family":[
 e(I,'    if !family.is_empty() && iface.family != family {','    if false && iface.family != family {','getter hands out any family'),
 e(I,'    GETTER_FAMILIES.iter().position(|f| !f.is_empty() && *f == fam)','    GETTER_FAMILIES.iter().position(|f| f.is_empty() || *f == fam)','every getter generic'),
 e(I,'        get_checked("ISteamUtils", 0, pipe, v.as_deref())','        get_checked("", 0, pipe, v.as_deref())','GetISteamUtils hands out anything'),
],
"m2-session-load":[
 e(SS,'.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)','.custom_flags(libc::O_NONBLOCK)','links followed'),
 e(SS,'is_file && uid == me && ','is_file && ','other owners trusted'),
 e(SS,'mode & 0o077 == 0','mode & 0o007 == 0','group-readable trusted'),
 e(SS,'len <= MAX_BYTES\n','len <= MAX_BYTES * 1024\n','huge files read'),
 e(SS,'    is_file && uid','    uid','FIFO read (would block)'),
 e(SS,'    if !acceptable(md.file_type().is_file(), md.uid(), md.mode(), md.len(), me) {','    if false {','rule not applied'),
],
"m2-abi-cpp":[
 e(ST,'        unsafe { std::ptr::write_bytes(ret.cast::<u8>(), 0, N) };','        unsafe { std::ptr::write_bytes(ret.cast::<u8>(), 0, N / 2) };','struct half filled'),
 e(ST,'    Pair(0, 0)\n','    Pair(0, 1)\n','pair leaves RDX set'),
 e(ST,'    hit(I, S);\n    0.0\n','    hit(I, S);\n    1.0\n','float stub returns 1'),
 e(I,'        session_static().map_or(0, |s| s.steam_id)','        session_static().map_or(0, |s| s.steam_id ^ 1)','wrong SteamID by value'),
 e(G,'version: "STEAMHTMLSURFACE_INTERFACE_VERSION_005", methods: &[\n        Method { name: "~destructor (complete)", ret: Int, sig: "void()" },\n        Method { name: "~destructor (deleting)", ret: Int, sig: "void()" },\n','version: "STEAMHTMLSURFACE_INTERFACE_VERSION_005", methods: &[\n        Method { name: "~destructor (complete)", ret: Int, sig: "void()" },\n','one destructor slot missing'),
],
}
for k_,v in sets.items():
    for x in v:
        s=open(x["file"]).read(); n=s.count(x["find"]); assert n==1,(k_,x["why"],n)
    json.dump(v,open(f"verify/edits/{k_}.json","w"),indent=1)
print("ok")
