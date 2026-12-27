//! 红石线的扫描与缓存。
//!
//! 客户端自己就存着身边区块的方块状态，所以不需要问服务端：每隔一小会儿
//! `client_block_states` 批量读一片立方区域，把 id 换成 `BlockState`，解析出
//! `power` 与四个连接方向，缓存成一张"哪一格有线、几级、往哪连"的表。
//!
//! 节奏分三档：方块一变（`client_block_changed`）马上置脏、下一 tick 就全量重扫，
//! 放下去的红石立刻变成电缆；没变化时每 0.5 秒兜底全量重扫一次（换区、切维度、
//! 区块重载都能自己恢复）；已找到的红石线每 0.05 秒单独重读一遍，信号一变颜色
//! 数字立刻就跟着变。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use mod_api::ClientHost;

/// 有方块变化，下一次 tick 应当立刻全量重扫。
static DIRTY: AtomicBool = AtomicBool::new(false);

/// 钩子（`client_block_changed` / 区块载入卸载）里调：标记"该重扫了"。
pub fn mark_dirty() {
    DIRTY.store(true, Ordering::Relaxed);
}

/// 全量重扫的最短间隔：红石时钟高频抖动时，别每 tick 都扫一整片。
const FULL_GAP_MS: u64 = 40;
/// 没变化时的兜底全量重扫间隔。
const FULL_IDLE_MS: u64 = 500;
/// 已找到的红石线重读间隔。
const INC_MS: u64 = 50;

/// 电缆最多画多少格：优先占 3/4 的四边形额度，实际按每格画出来的数量动态收口。
pub const MAX_CABLE: usize = 800;
/// 最近多少格红石线写数字（数字比电缆贵，吃剩下的额度）。
pub const MAX_NUMBERS: usize = 300;

/// 宿主每次 `client_block_states` 最多读 65,536 个位置，这里留一点余量分批读。
const READ_BATCH: usize = 60_000;

/// 显示半径选项 → 格数。0=12 格，1=24 格，2=32 格，3=48 格。
pub fn radius_of(choice: u32) -> i32 {
    match choice {
        0 => 12,
        1 => 24,
        2 => 32,
        _ => 48,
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
    wires: Vec<Wire>,
    ids: HashMap<u32, Parsed>,
    /// 上次全量重扫的时刻（`host.millis()`）。
    last_full: u64,
    /// 上次读取的时刻，增量重读按它节流。
    last_read: u64,
    /// 上次全量重扫时玩家所在的方块。
    anchor: [i32; 3],
    radius: i32,
    full_done: bool,
}

impl Cache {
    fn new() -> Self {
        Self {
            wires: Vec::new(),
            ids: HashMap::new(),
            last_full: 0,
            last_read: 0,
            anchor: [i32::MIN, i32::MIN, i32::MIN],
            radius: 32,
            full_done: false,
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

/// 每 tick 一次：维护那张表。
pub fn tick(host: &mut dyn ClientHost) {
    let active = host.on(crate::MOD_ID)
        && host.setting_bool("enabled").unwrap_or(true)
        && host.playing();
    if !active {
        let mut cache = lock();
        cache.wires.clear();
        cache.ids.clear();
        cache.full_done = false;
        cache.last_full = 0;
        cache.last_read = 0;
        DIRTY.store(false, Ordering::Relaxed);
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
    let dirty = DIRTY.swap(false, Ordering::Relaxed);
    let anchor = [
        at[0].floor() as i32,
        at[1].floor() as i32,
        at[2].floor() as i32,
    ];

    // 决定这一次是全量重扫，还是只重读已经找到的那些格。
    let positions = {
        let mut cache = lock();
        // 玩家挪出半径的 1/4 才重扫整片：近处 3/4 半径以内始终有缓存覆盖，走两步不用反复重扫。
        let step = (radius / 4).max(2);
        let moved = (anchor[0] - cache.anchor[0]).abs() > step
            || (anchor[1] - cache.anchor[1]).abs() > step
            || (anchor[2] - cache.anchor[2]).abs() > step;
        let gap_ok = now.saturating_sub(cache.last_full) >= FULL_GAP_MS;
        let full = (dirty && gap_ok)
            || !cache.full_done
            || cache.radius != radius
            || moved
            || now.saturating_sub(cache.last_full) >= FULL_IDLE_MS;
        if dirty && !full {
            // 这一 tick 不扫，但下个 tick 还要接着扫。
            DIRTY.store(true, Ordering::Relaxed);
        }
        let due = full || now.saturating_sub(cache.last_read) >= INC_MS;
        if !due {
            return;
        }
        cache.last_read = now;
        if full {
            cache.full_done = true;
            cache.radius = radius;
            cache.last_full = now;
            cache.anchor = anchor;
            region(anchor, radius)
        } else if cache.wires.is_empty() {
            return;
        } else {
            cache.wires.iter().map(|wire| wire.pos).collect()
        }
    };
    if positions.is_empty() {
        return;
    }
    // 一次全量读数可能超过宿主单次 65,536 个位置的上限，分批读完再拼起来。
    let mut ids: Vec<Option<u32>> = Vec::with_capacity(positions.len());
    for batch in positions.chunks(READ_BATCH) {
        let Some(part) = host.client_block_states(batch) else {
            return;
        };
        if part.len() != batch.len() {
            return;
        }
        ids.extend(part);
    }

    // 没见过的 id 先解析一次。
    let mut unknown: Vec<u32> = Vec::new();
    {
        let cache = lock();
        for id in ids.iter().flatten() {
            if !cache.ids.contains_key(id) && !unknown.contains(id) {
                unknown.push(*id);
            }
        }
    }
    if !unknown.is_empty() {
        let mut parsed: Vec<(u32, Parsed)> = Vec::with_capacity(unknown.len());
        for id in unknown {
            parsed.push((id, parse(host, id)));
        }
        let mut cache = lock();
        for (id, value) in parsed {
            cache.ids.insert(id, value);
        }
    }

    // 按这次读到的 id 重建表，顺序与 positions 一一对应。
    let mut wires: Vec<Wire> = Vec::new();
    {
        let cache = lock();
        for (index, id) in ids.iter().enumerate() {
            let Some(id) = id else {
                continue;
            };
            let Some(parsed) = cache.ids.get(id) else {
                continue;
            };
            if !parsed.wire {
                continue;
            }
            wires.push(Wire {
                pos: positions[index],
                power: parsed.power,
                sides: parsed.sides,
            });
        }
    }
    lock().wires = wires;
}

/// 以玩家为心的一片立方区域，往下往上各 8 格：够看到脚下的线路，也不至于读太多。
fn region(anchor: [i32; 3], radius: i32) -> Vec<[i32; 3]> {
    let vertical = 8;
    let mut positions =
        Vec::with_capacity(((radius * 2 + 1) * (radius * 2 + 1) * (vertical * 2 + 1)) as usize);
    for dy in -vertical..=vertical {
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                positions.push([anchor[0] + dx, anchor[1] + dy, anchor[2] + dz]);
            }
        }
    }
    positions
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
            .iter()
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
