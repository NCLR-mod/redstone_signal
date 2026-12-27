//! 红石线的扫描与缓存。
//!
//! 客户端自己存着身边区块的方块状态，不用问服务端。这里维护一张
//! "哪一格有线、几级、往哪连"的表，靠两条路一起维护——既不漏更新，也不卡：
//!
//!   * **事件定向更新**：`client_block_changed` 报哪一格变了，下一 tick 只读那一格
//!     和它上下左右相邻的几格，马上插入 / 更新 / 删掉表里的记录。放红石、拆红石、
//!     信号沿线路传开，都在一个 tick 内反映出来，不用重扫整片；
//!   * **后台滚动扫描**：把玩家周围那一整片立方区域切成很多小片，每个 tick 只读
//!     一片（4096 格），一轮扫完（32 格约 0.9 秒）再整体换上新表。这样刚进世界、
//!     切维度、区块载入卸载后也能自己补齐；每一 tick 的读取量都很小很均匀，
//!     不会隔一会儿突然扫一大片导致卡一下。
//!
//! 另外每 50 ms 轻量重读一遍最近的已有红石线（最多 600 格）作为兜底。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use mod_api::ClientHost;

/// 电缆最多画多少格：优先占 3/4 的四边形额度，实际按每格画出来的数量动态收口。
pub const MAX_CABLE: usize = 800;
/// 最近多少格红石线写数字（数字比电缆贵，吃剩下的额度）。
pub const MAX_NUMBERS: usize = 300;

/// 滚动扫描：单个 tick 最多读多少格。
const SWEEP_SLICE: usize = 4096;
/// 滚动扫描的上下范围（各 8 格）。
const VERTICAL: i32 = 8;
/// 定向更新一次最多攒多少个位置，攒不下就改成一整轮重扫。
const MAX_PENDING: usize = 2048;
/// 宿主单次 `client_block_states` 上限 65,536 个位置，大批量读时留余量。
const READ_BATCH: usize = 60_000;
/// 兜底重读已有红石线的间隔与数量上限。
const INC_MS: u64 = 50;
const MAX_INC: usize = 600;

/// 显示半径选项 → 格数。0=12 格，1=24 格，2=32 格，3=48 格。
pub fn radius_of(choice: u32) -> i32 {
    match choice {
        0 => 12,
        1 => 24,
        2 => 32,
        _ => 48,
    }
}

/// 待处理的定向更新位置，以及"要求从头重扫"的标记。钩子里只记下来，下一 tick 统一处理。
struct Pending {
    positions: Vec<[i32; 3]>,
    resync: bool,
}

fn pending_slot() -> &'static Mutex<Pending> {
    static SLOT: OnceLock<Mutex<Pending>> = OnceLock::new();
    SLOT.get_or_init(|| {
        Mutex::new(Pending {
            positions: Vec::new(),
            resync: false,
        })
    })
}

/// 钩子（`client_block_changed`）里调：记下变了的方块位置，下一 tick 定向更新。
pub fn note_changed(pos: [i32; 3]) {
    let mut p = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
    if p.positions.len() < MAX_PENDING {
        p.positions.push(pos);
    } else if !p.resync {
        // 一下子变了太多格（比如整条线路同时更新），攒不下就改成从头扫一轮。
        p.resync = true;
    }
}

/// 一格红石线。
#[derive(Clone, Copy)]
pub struct Wire {
    pub pos: [i32; 3],
    /// `power` 属性，0～15。
    pub power: u8,
    /// 四个方向的连接：0 不相连，1 平连（`side`），2 往上连（`up`）。顺序 北 东 南 西。
    pub sides: [u8; 4],
}

/// 一个方块状态 id 解析出来的东西，按 id 缓存，一局里每个 id 只解析一次。
#[derive(Clone, Copy)]
struct Parsed {
    wire: bool,
    power: u8,
    sides: [u8; 4],
}

const NOT_WIRE: Parsed = Parsed {
    wire: false,
    power: 0,
    sides: [0; 4],
};

struct Cache {
    wires: HashMap<[i32; 3], Wire>,
    ids: HashMap<u32, Parsed>,
    // 滚动扫描的状态
    sweeping: bool,
    sweep_anchor: [i32; 3],
    sweep_radius: i32,
    sweep_cursor: usize,
    sweep_found: Vec<Wire>,
    /// 这一轮扫描期间收到的定向更新，扫完换表时盖上去，免得旧结果把新状态盖回去。
    sweep_updates: HashMap<[i32; 3], Option<Wire>>,
    // 兜底重读
    last_inc: u64,
}

impl Cache {
    fn new() -> Self {
        Self {
            wires: HashMap::new(),
            ids: HashMap::new(),
            sweeping: false,
            sweep_anchor: [i32::MIN, i32::MIN, i32::MIN],
            sweep_radius: 32,
            sweep_cursor: 0,
            sweep_found: Vec::new(),
            sweep_updates: HashMap::new(),
            last_inc: 0,
        }
    }
}

fn cache_slot() -> &'static Mutex<Cache> {
    static SLOT: OnceLock<Mutex<Cache>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Cache::new()))
}

fn lock() -> std::sync::MutexGuard<'static, Cache> {
    cache_slot().lock().unwrap_or_else(|e| e.into_inner())
}

/// 每 tick 一次：维护那张表。每个 tick 只做很小的工作量。
pub fn tick(host: &mut dyn ClientHost) {
    let active = host.on(crate::MOD_ID)
        && host.setting_bool("enabled").unwrap_or(true)
        && host.playing();
    if !active {
        let mut cache = lock();
        cache.wires.clear();
        cache.ids.clear();
        cache.sweeping = false;
        cache.sweep_cursor = 0;
        cache.sweep_found.clear();
        cache.sweep_updates.clear();
        cache.last_inc = 0;
        let mut p = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
        p.positions.clear();
        p.resync = false;
        return;
    }
    let Some(player) = host.local_player() else {
        return;
    };
    let Some(at) = player.entity().position(host) else {
        return;
    };
    let radius = radius_of(host.setting_choice("range").unwrap_or(2));
    let now = host.millis();
    let (pending, resync) = {
        let mut p = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut p.positions),
            std::mem::replace(&mut p.resync, false),
        )
    };
    let anchor = [
        at[0].floor() as i32,
        at[1].floor() as i32,
        at[2].floor() as i32,
    ];

    // 1. 事件定向更新：变了的那格 + 上下左右相邻几格（邻格红石线的连接方向可能跟着变）。
    if !pending.is_empty() {
        let mut query: Vec<[i32; 3]> = Vec::with_capacity(pending.len() * 7);
        for &[x, y, z] in &pending {
            query.push([x, y, z]);
            query.push([x + 1, y, z]);
            query.push([x - 1, y, z]);
            query.push([x, y, z + 1]);
            query.push([x, y, z - 1]);
            query.push([x, y + 1, z]);
            query.push([x, y - 1, z]);
        }
        query.sort_unstable();
        query.dedup();
        apply_updates(host, &query);
    }

    // 2. 滚动扫描：这一 tick 只读一小片；扫完最后一小片就用新表整体替换旧表。
    let slice = {
        let mut cache = lock();
        let step = (radius / 4).max(2);
        // 只有刚开局 / 被要求重扫 / 半径变了 / 瞬移走远了，才丢掉进度从头扫；
        // 正常走动不打断正在进行的一轮，免得一直在走路就永远扫不完。
        let far = cache.sweeping
            && ((anchor[0] - cache.sweep_anchor[0]).abs() > step * 2
                || (anchor[1] - cache.sweep_anchor[1]).abs() > step * 2
                || (anchor[2] - cache.sweep_anchor[2]).abs() > step * 2);
        let restart = resync || !cache.sweeping || cache.sweep_radius != radius || far;
        if restart {
            cache.sweeping = true;
            cache.sweep_anchor = anchor;
            cache.sweep_radius = radius;
            cache.sweep_cursor = 0;
            cache.sweep_found.clear();
            cache.sweep_updates.clear();
        }
        let total = sweep_total(radius);
        let start = cache.sweep_cursor;
        let end = (start + SWEEP_SLICE).min(total);
        cache.sweep_cursor = end;
        let positions = slice_positions(cache.sweep_anchor, radius, start, end);
        (positions, end >= total, radius)
    };
    let (slice_positions, finished, slice_radius) = slice;
    if !slice_positions.is_empty() {
        // 单次读数可能超过宿主单次 65,536 个位置的上限，分批读（SWEEP_SLICE 远小于上限，一般一次就够）。
        let mut ids: Vec<Option<u32>> = Vec::with_capacity(slice_positions.len());
        let mut ok = true;
        for batch in slice_positions.chunks(READ_BATCH) {
            match host.client_block_states(batch) {
                Some(part) if part.len() == batch.len() => ids.extend(part),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            register_ids(host, &ids);
            let mut cache = lock();
            for (i, id) in ids.iter().enumerate() {
                let Some(id) = id else {
                    continue;
                };
                let parsed = cache.ids.get(id).copied();
                let Some(parsed) = parsed else {
                    continue;
                };
                if !parsed.wire {
                    continue;
                }
                cache.sweep_found.push(Wire {
                    pos: slice_positions[i],
                    power: parsed.power,
                    sides: parsed.sides,
                });
            }
            if finished {
                let mut map: HashMap<[i32; 3], Wire> =
                    HashMap::with_capacity(cache.sweep_found.len() * 2);
                for w in cache.sweep_found.drain(..) {
                    map.insert(w.pos, w);
                }
                // 这一轮扫描期间收到的定向更新，盖在扫描结果上面。
                for (pos, upd) in cache.sweep_updates.drain() {
                    match upd {
                        Some(w) => {
                            map.insert(pos, w);
                        }
                        None => {
                            map.remove(&pos);
                        }
                    }
                }
                cache.wires = map;
                cache.sweeping = false;
                cache.sweep_cursor = 0;
                cache.sweep_radius = slice_radius;
            }
        }
    }

    // 3. 兜底：每 50 ms 重读最近已有的红石线（最多 600 格），事件漏了也能跟上。
    let due = {
        let mut cache = lock();
        if now.saturating_sub(cache.last_inc) >= INC_MS {
            cache.last_inc = now;
            true
        } else {
            false
        }
    };
    if due {
        let positions: Vec<[i32; 3]> = {
            let cache = lock();
            if cache.wires.is_empty() {
                Vec::new()
            } else {
                let mut picked: Vec<(i64, [i32; 3])> = cache
                    .wires
                    .keys()
                    .map(|&pos| {
                        let dx = (pos[0] - anchor[0]) as i64;
                        let dy = (pos[1] - anchor[1]) as i64;
                        let dz = (pos[2] - anchor[2]) as i64;
                        (dx * dx + dy * dy + dz * dz, pos)
                    })
                    .collect();
                picked.sort_unstable_by_key(|e| e.0);
                picked.truncate(MAX_INC);
                picked.into_iter().map(|e| e.1).collect()
            }
        };
        // 注意：正在扫描的那一片由扫描自己负责，这里只补已有记录。
        if !positions.is_empty() {
            apply_updates(host, &positions);
        }
    }
}

/// 读一批位置并更新表：是红石线就插入/覆盖，不是就删掉。这一轮扫描期间的变化也记下来。
fn apply_updates(host: &dyn ClientHost, positions: &[[i32; 3]]) {
    if positions.is_empty() {
        return;
    }
    let Some(ids) = host.client_block_states(positions) else {
        return;
    };
    if ids.len() != positions.len() {
        return;
    }
    register_ids(host, &ids);
    let mut cache = lock();
    for (i, id) in ids.iter().enumerate() {
        let pos = positions[i];
        let value = match id {
            Some(id) => {
                let parsed = cache.ids.get(id).copied();
                match parsed {
                    Some(p) if p.wire => Some(Wire {
                        pos,
                        power: p.power,
                        sides: p.sides,
                    }),
                    _ => None,
                }
            }
            // 区块没载入：这格现在读不到，清掉旧记录。
            None => None,
        };
        match value {
            Some(w) => {
                cache.wires.insert(pos, w);
            }
            None => {
                cache.wires.remove(&pos);
            }
        }
        if cache.sweeping {
            cache.sweep_updates.insert(pos, value);
        }
    }
}

/// 没见过的方块状态 id 先解析一次并记进缓存。
fn register_ids(host: &dyn ClientHost, ids: &[Option<u32>]) {
    let mut unknown: Vec<u32> = Vec::new();
    {
        let cache = lock();
        for id in ids.iter().flatten() {
            if !cache.ids.contains_key(id) && !unknown.contains(id) {
                unknown.push(*id);
            }
        }
    }
    if unknown.is_empty() {
        return;
    }
    let mut parsed: Vec<(u32, Parsed)> = Vec::with_capacity(unknown.len());
    for id in unknown {
        parsed.push((id, parse(host, id)));
    }
    let mut cache = lock();
    for (id, value) in parsed {
        cache.ids.insert(id, value);
    }
}

/// 一整片扫描区域一共有多少格。
fn sweep_total(radius: i32) -> usize {
    let side = (radius * 2 + 1) as usize;
    let layers = (VERTICAL * 2 + 1) as usize;
    side * side * layers
}

/// 把扫描区域按序号切成小片，取 `start..end` 这一段对应的方块位置。
fn slice_positions(anchor: [i32; 3], radius: i32, start: usize, end: usize) -> Vec<[i32; 3]> {
    let side = (radius * 2 + 1) as usize;
    let plane = side * side;
    let mut out = Vec::with_capacity(end.saturating_sub(start));
    for idx in start..end {
        let layer = (idx / plane) as i32 - VERTICAL;
        let rem = idx % plane;
        let dx = (rem / side) as i32 - radius;
        let dz = (rem % side) as i32 - radius;
        out.push([anchor[0] + dx, anchor[1] + layer, anchor[2] + dz]);
    }
    out
}

/// 把方块状态 id 解析成"是不是红石线、几级、往哪连"。
fn parse(host: &dyn ClientHost, id: u32) -> Parsed {
    let Some(state) = host.block_state_from_id(id) else {
        return NOT_WIRE;
    };
    if state.block().id(host) != "minecraft:redstone_wire" {
        return NOT_WIRE;
    }
    let Some(text) = host.block_state_string(state) else {
        return NOT_WIRE;
    };
    // `minecraft:redstone_wire[east=none,north=none,power=0,south=none,west=none]`
    let inner = match text.split_once('[') {
        Some((_, rest)) => rest.trim_end_matches(']'),
        None => return NOT_WIRE,
    };
    let mut parsed = Parsed {
        wire: true,
        power: 0,
        sides: [0; 4],
    };
    for pair in inner.split(',') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "power" => parsed.power = value.parse().unwrap_or(0).min(15),
            "north" => parsed.sides[0] = side_of(value),
            "east" => parsed.sides[1] = side_of(value),
            "south" => parsed.sides[2] = side_of(value),
            "west" => parsed.sides[3] = side_of(value),
            _ => {}
        }
    }
    parsed
}

fn side_of(value: &str) -> u8 {
    match value {
        "side" => 1,
        "up" => 2,
        _ => 0,
    }
}

/// 渲染用：把缓存的表按到镜头的距离排好，近的在前，最多取 `limit` 格。
pub fn nearest(camera: [f64; 3], limit: usize) -> Vec<Wire> {
    let mut picked: Vec<(f64, Wire)> = {
        let cache = lock();
        cache
            .wires
            .values()
            .map(|wire| {
                let dx = wire.pos[0] as f64 + 0.5 - camera[0];
                let dy = wire.pos[1] as f64 + 0.5 - camera[1];
                let dz = wire.pos[2] as f64 + 0.5 - camera[2];
                (dx * dx + dy * dy + dz * dz, *wire)
            })
            .collect()
    };
    picked.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    picked.truncate(limit);
    picked.into_iter().map(|(_, wire)| wire).collect()
}