#!/usr/bin/env python3
"""Planted defects for the milestone 3 rows. Run from the repo root; every
anchor must match exactly once."""
import json, os, sys
SC='crates/hearth-steamclient/src/'
CB=SC+'callbacks.rs'; US=SC+'userstats.rs'; LK=SC+'link.rs'; SM=SC+'stats_methods.rs'; IF=SC+'interfaces.rs'; LIB=SC+'lib.rs'
ST='crates/providers/hearth-steam/src/stats.rs'; LB='crates/providers/hearth-steam/src/library.rs'
SL='apps/hearth/src/steamlink.rs'
def e(f, find, rep, why): return {"file": f, "find": find, "replace": rep, "why": why}
rows = {
"m3-schema": [
 e(ST, '        2 | 4 | 6 => Kv::Int(i32::from_le_bytes(take::<4>(buf, pos)?) as i64),', '        2 | 4 | 6 => Kv::Int(i64::from(u32::from_le_bytes(take::<4>(buf, pos)?))),', 'int32 read unsigned'),
 e(ST, '            if depth >= MAX_DEPTH {', '            if depth >= MAX_DEPTH * 100 {', 'no depth limit'),
 e(ST, '                if t == 8 || t == 11 {', '                if t == 8 {', 'alternate end byte unknown'),
 e(ST, '                1 => Some(StatKind::Int),\n                2 => Some(StatKind::Float),', '                1 => Some(StatKind::Float),\n                2 => Some(StatKind::Int),', 'int and float swapped'),
 e(ST, 'let Some(bit) = bit.and_then(|n| u8::try_from(n).ok()).filter(|n| *n < 32) else { continue };', 'let Some(bit) = bit.and_then(|n| u8::try_from(n).ok()) else { continue };', 'bit 32+ accepted'),
 e(ST, '                if bits.iter().any(|a| a.bit == bit || a.name == aname) {', '                if bits.iter().any(|a| a.bit == bit) {', 'duplicate achievement name kept'),
 e(ST, '                .get(language)\n                .or_else(|| self.get("english"))', '                .get("english")\n                .or_else(|| self.get(language))', 'language ignored'),
 e(ST, '    if resp.game_id() != game_id(appid) {\n        return None;\n    }', '', 'another game answer accepted'),
 e(ST, '    req.set_steam_id_for_user(steam_id);', '    req.set_steam_id_for_user(steam_id + 1);', 'stats of another account requested'),
 e(ST, '    req.set_settee_steam_id(steam_id);', '    req.set_settee_steam_id(0);', 'store target not own account'),
 e(ST, '            if *t != 0 {', '            if *t == 0 {', 'unlock times inverted'),
],
"m3-callbacks": [
 e(CB, '    let Some(front) = st.queue.front_mut() else { return false };', '    let Some(front) = st.queue.back_mut() else { return false };', 'LIFO instead of FIFO'),
 e(CB, '    state().queue.pop_front().is_some()', '    state().queue.pop_back().is_some()', 'frees the wrong end'),
 e(CB, 'Some((id, data, _)) => *id == expected && !buf.is_null() && size >= 0 && data.len() <= size as usize,', 'Some((_, data, _)) => !buf.is_null() && size >= 0 && data.len() <= size as usize,', 'any callback id accepted'),
 e(CB, 'Some((id, data, _)) => *id == expected && !buf.is_null() && size >= 0 && data.len() <= size as usize,', 'Some((id, _, _)) => *id == expected && !buf.is_null(),', 'small buffer overrun'),
 e(CB, '    let (_, data, was_failed) = st.results.remove(&call).expect("checked");', '    let (_, data, was_failed) = st.results.get(&call).cloned().expect("checked");', 'result handed out twice'),
 e(CB, '    set_failed(u8::from(was_failed));\n    true', '    set_failed(0);\n    true', 'failed call reported ok'),
 e(CB, '    b.extend(steam_id.to_le_bytes());\n    b.extend([0; 4]);\n    b\n}', '    b.extend([0; 4]);\n    b.extend(steam_id.to_le_bytes());\n    b\n}', 'CSteamID at the wrong offset'),
 e(CB, '    let len = name.iter().position(|c| *c == 0).unwrap_or(name.len()).min(127);', '    let len = name.iter().position(|c| *c == 0).unwrap_or(name.len()).min(128);', 'name not NUL-terminated'),
 e(CB, '    NEXT_CALL.fetch_add(1, Ordering::Relaxed)', '    NEXT_CALL.load(Ordering::Relaxed)', 'same handle for every call'),
 e(CB, 'let m = CallbackMsg { h_steam_user: 1, i_callback: front.id,', 'let m = CallbackMsg { h_steam_user: 0, i_callback: front.id,', 'wrong HSteamUser'),
],
"m3-wire": [
 e(US, "            '\\t' => o.push_str(\"\\\\t\"),", "            '\\t' => o.push('\\t'),", 'tab not escaped'),
 e(US, '                let v = u8::from_str_radix(&h, 16).ok().filter(|v| *v < 0x20 || *v == 0x7f)?;', '                let v = u8::from_str_radix(&h, 16).ok()?;', 'any \\x escape accepted'),
 e(US, '                    if t.stats.iter().any(|s| s.id == id || (!name.is_empty() && s.name == name)) {', '                    if t.stats.iter().any(|s| s.id == id) {', 'duplicate stat name accepted'),
 e(US, '                    let bit: u8 = bit.parse().ok().filter(|b| *b < 32)?;', '                    let bit: u8 = bit.parse().ok()?;', 'bit 32+ accepted'),
 e(US, "if !t.stats.iter().any(|s| s.id == stat && s.kind == Kind::Block) ||", "if !t.stats.iter().any(|s| s.id == stat) ||", 'achievement on a non-block stat'),
 e(US, '        ended.then_some((eresult, t))', '        Some((eresult, t))', 'unterminated block accepted'),
 e(US, '        self.stat(name, &[Kind::Int]).map(|s| s.value as i32)', '        self.stat(name, &[Kind::Int]).map(|s| s.stored as i32)', 'get shows Valve value not current'),
 e(US, '        self.stat_mut(name, &[Kind::Float]).map(|s| s.value = v.to_bits()).is_some()', '        self.stat_mut(name, &[Kind::Float, Kind::AvgRate]).map(|s| s.value = v.to_bits()).is_some()', 'avgrate settable'),
 e(US, '        if s.value & (1 << bit) == 0 {\n            s.value |= 1 << bit;\n            self.achs[i].unlock_time = now;\n        }', '        s.value |= 1 << bit;\n        self.achs[i].unlock_time = now;', 'relock time overwritten'),
 e(US, "        self.stats.iter().filter(|s| s.value != s.stored).map(|s| (s.id, s.value)).collect()", "        self.stats.iter().map(|s| (s.id, s.value)).collect()", 'unchanged stats sent'),
 e(US, '                s.stored = *v;\n                s.value = *v;', '                s.stored = *v;', 'revert ignored'),
 e(US, '            b"hidden" => Some(if a.hidden { c"1" } else { c"0" }),', '            b"hidden" => Some(c"0"),', 'hidden never shown'),
],
"m3-link-client": [
 e(LK, '        if l == "end\\n" {\n            return Some(out);', '        if l.starts_with("end") {\n            return Some(out);', 'cut-off end accepted'),
 e(LK, '        if n == 0 || out.len() + l.len() > MAX_ANSWER {', '        if n == 0 {', 'no size cap'),
 e(LK, '    request("hello\\n", Duration::from_millis(300)).is_some_and(|a| a == "hello\\t1\\nend\\n")', '    request("hello\\n", Duration::from_millis(300)).is_some_and(|a| a.starts_with("hello\\t1"))', 'loose online answer'),
 e(LK, '            if at.elapsed() >= Duration::from_secs(5) && !REFRESHING.swap(true, Ordering::AcqRel) {', '            if false {', 'stale answer never refreshed'),
 e(LK, '                    REFRESHING.store(false, Ordering::Release);\n                });', '                });', 'refresh only once'),
 e(LK, '    if !line.ends_with(\'\\n\') {\n        s.write_all(b"\\n").ok()?;\n    }', '', 'request without newline'),
 e(LK, '                for job in rx {\n                    crate::guard((), job);\n                }', '                for job in rx {\n                    std::thread::spawn(job);\n                }', 'jobs out of order'),
],
"m3-stats-methods": [
 e(SM, '    let Some(ans) = link::request("stats\\n", VALVE_TIMEOUT) else { return RESULT_NO_CONNECTION };', '    let Some(ans) = link::request("stats\\n", VALVE_TIMEOUT) else { return RESULT_OK };', 'no link reported ok'),
 e(SM, '    if eresult != 1 {\n        return eresult as u32;\n    }', '', 'refused table installed'),
 e(SM, '    let Some(ans) = link::request("stats\\n", VALVE_TIMEOUT) else { return RESULT_NO_CONNECTION };\n    let Some((eresult, mut table)) = Table::decode(&ans) else { return RESULT_FAIL };', '    let Some(ans) = link::request("stats\\n", VALVE_TIMEOUT) else { return RESULT_NO_CONNECTION };\n    let Some((eresult, mut table)) = Table::decode(&ans) else { return RESULT_OK };', 'broken answer ok'),
 e(SM, "callbacks::post(callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(game_id(appid), r, steam_id));", "callbacks::post(callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(game_id(appid) + 1, r, steam_id));", 'wrong game id'),
 e(SM, '    let Some((appid, _)) = session() else { return false };\n    if with_table', '    let appid = session().map_or(0, |s| s.0);\n    if with_table', 'store without session'),
 e(SM, '                    if e == 1 {\n                        with_table(|t| {\n                            t.stored(&changes, new_crc, &reverted);', '                    if e == 1 {\n                        with_table(|t| {\n                            t.stored(&changes, crc, &reverted);', 'old crc kept after a store'),
 e(SM, '        for (id, v) in old.changes() {\n            if let Some(s) = table.stats.iter_mut().find(|s| s.id == id) {\n                s.value = v;\n            }\n        }', '', 'refetch drops unsaved changes'),
 e(SM, '        let result = if changes.is_empty() {\n            RESULT_OK', '        let result = if false {\n            RESULT_OK', 'Valve asked for nothing'),
 e(SM, '                    if e == 1 {\n                        with_table(|t| {', '                    if true {\n                        with_table(|t| {', 'refused store marked stored'),
 e(SM, '        if result == RESULT_OK {\n            for u in unlocks {', '        {\n            for u in unlocks {', 'unlocks reported after refusal'),
 e(SM, "                if with_table(|t| t.achievement(&u)).is_some_and(|(on, _)| on) {", "                if true {", 'reverted unlock reported'),
 e(SM, '        let mine = own(user);', '        let mine = true;', 'other users answered'),
 e(SM, '    if own(user) { unsafe { get_stat_i(this, n, out) } } else { 0 }', '    unsafe { get_stat_i(this, n, out) }', 'other user stat read'),
 e(SM, '    if let Some(old) = t.current.replace(table) {\n        t.old.push(old);\n    }', '    t.current = Some(table);', 'old strings freed'),
 e(SM, '        None => 0,\n    })\n}\n\n/// `ESteamAPICallFailure`', '        None => 1,\n    })\n}\n\n/// `ESteamAPICallFailure`', 'unknown call completed'),
],
"m3-link-server": [
 e(SL, '        return format!("hello\\t{}\\nend\\n", u8::from(valve.online()));', '        return "hello\\t1\\nend\\n".to_owned();', 'online claimed'),
 e(SL, '            Some(u) => Table::default().encode(u.eresult),', '            Some(u) => table_from(&u).encode(1),', 'refusal shown as data'),
 e(SL, '            None => Table::default().encode(3),', '            None => Table::default().encode(1),', 'no Valve shown ok'),
 e(SL, '            None => userstats::encode_stored(3, crc, &[]),', '            None => userstats::encode_stored(1, crc, &[]),', 'store without Valve ok'),
 e(SL, '        if !name.is_empty() && t.stats.iter().any(|s| s.name == name) {', '        if false {', 'duplicate names passed on'),
 e(SL, '            let unlock_time = if unlocked { u.unlock_times.get(&(d.id, a.bit)).copied().unwrap_or(0) } else { 0 };', '            let unlock_time = u.unlock_times.get(&(d.id, a.bit)).copied().unwrap_or(0);', 'locked achievement with a time'),
 e(SL, '    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;', '    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;', 'socket open to all'),
 e(SL, '        self.task.abort();\n        let _ = std::fs::remove_file(&self.path);', '        self.task.abort();', 'socket left behind'),
 e(SL, '    if r.read_line(&mut line).await.is_err() || !line.ends_with(\'\\n\') {', '    if r.read_line(&mut line).await.is_err() {', 'partial request answered'),
],
"m3-presence": [
 e(LB, '        g.set_game_id(u64::from(appid));', '        g.set_game_id(u64::from(appid) + 1);', 'wrong game playing'),
 e(LB, '    if let Some(appid) = appid {\n        let mut g = GamePlayed::new();', '    if let Some(appid) = appid.or(Some(1)) {\n        let mut g = GamePlayed::new();', 'stop still plays'),
 e(LB, '    let key = format!("\\"FriendStoreLocalPrefs_{account}\\"");', '    let key = "\\"FriendStoreLocalPrefs_".to_owned();', 'other account choice read'),
 e(LB, '    digits.parse().ok().filter(|s| *s <= 7 && *s != 5 && *s != 6)', '    digits.parse().ok()', 'invalid persona state used'),
],
"m3-logged-on": [
 e(IF, '    crate::guard(0, || i8::from(session_static().is_some_and(|s| s.online) && crate::link::online()))', '    crate::guard(0, || i8::from(crate::link::online()))', 'unconfirmed session logged on'),
 e(IF, '    crate::guard(0, || i8::from(session_static().is_some_and(|s| s.online) && crate::link::online()))', '    crate::guard(0, || i8::from(session_static().is_some_and(|s| s.online)))', 'no link logged on'),
 e(IF, '        session_str(|s| s.persona_name.as_ref().map_or(c"".as_ptr(), |n| n.as_ptr()))', '        session_str(|s| s.persona_name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()))', 'null name'),
],
"m3-abi-stats": [
 e(CB, '    b.extend(steam_id.to_le_bytes());\n    b.extend([0; 4]);\n    b\n}', '    b.extend([0; 4]);\n    b.extend(steam_id.to_le_bytes());\n    b\n}', 'CSteamID at the wrong offset'),
 e(CB, '    b.push(0);\n    let mut n = [0u8; 128];', '    let mut n = [0u8; 128];', 'name one byte early'),
 e(CB, '    b.extend(id.to_le_bytes());\n    b.extend(size.to_le_bytes());', '    b.extend(size.to_le_bytes());\n    b.extend(id.to_le_bytes());', 'call completed fields swapped'),
 e(SM, 'unsafe extern "C" fn set_stat_f(_this: *mut c_void, n: *const c_char, v: f32) -> i8 {', 'unsafe extern "C" fn set_stat_f(_this: *mut c_void, n: *const c_char, v: f64) -> i8 {\n    let v = v as f32;', 'float argument read as double'),
 e(LIB, '        let got = unsafe { callbacks::get(msg.cast()) };', '        let got = false && unsafe { callbacks::get(msg.cast()) };', 'callbacks never delivered'),
 e(SM, '                    callbacks::post(callbacks::USER_ACHIEVEMENT_STORED, callbacks::user_achievement_stored(gid, u.as_bytes(), 0, 0));', '', 'unlock never reported'),
],
}
os.makedirs('verify/edits', exist_ok=True)
bad = 0
for row, edits in rows.items():
    for x in edits:
        n = open(x['file']).read().count(x['find'])
        if n != 1:
            print(f"{row}: {x['why']}: anchor found {n} times", file=sys.stderr); bad += 1
    json.dump(edits, open(f'verify/edits/{row}.json', 'w'), indent=1)
sys.exit(1 if bad else 0) if bad else print("ok")
