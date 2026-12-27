//! 画电缆与信号数字。
//!
//! 原版红石线的贴图是平铺的一张图，只贴在方块底下 1/16 的高度上（模型里
//! `from [0, 0.25, 0]`）。本包就在它上面一点点的位置铺一层自绘的四边形：
//!
//!   * 深红的"包边"（宽 0.30 格）在外、亮红的"线芯"（宽 0.17 格）在内，两层
//!     差不到 0.005 格高，既盖住原版那两像素宽的贴图，又有电缆的立体感；
//!   * 每格中心一个稍大的方接头，四个方向各铺半格，`up` 再补一段竖起来的线；
//!   * 通电越高线芯越亮，`power=0` 压成暗红 —— 一眼看出哪段没电。
//!
//! 数字走 `WorldDrawContext::text`：游戏字体、面向镜头、带名牌那种深色底，
//! 并且 `scale_with_distance`，离远了也不缩成一个小点。

use mod_api::{ClientHost, SubmitCustomGeometryEvent, WorldDepth, WorldQuad, WorldText};

use crate::wires::{Wire, MAX_CABLE, MAX_NUMBERS};

/// 平铺那层的半宽（格）。
const OUTER_HALF: f64 = 0.15;
/// 线芯的半宽（格）。
const CORE_HALF: f64 = 0.085;
/// 中心接头的半宽（格）。
const NODE_OUTER: f64 = 0.19;
const NODE_CORE: f64 = 0.115;
/// 外层与线芯的高度：原版红石线在方块底往上 1/16（0.015625），这两层都高一点点。
const Y_OUTER: f64 = 0.0196;
const Y_CORE: f64 = 0.0232;
/// 竖起来那一段往外挪一点，免得和横的贴在一起闪。
const RISER_OUT: f64 = 0.004;

pub fn draw(host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
    if !host.on(crate::MOD_ID) || !host.setting_bool("enabled").unwrap_or(true) {
        return;
    }
    let camera = event.view.camera;
    let depth = if host.setting_choice("depth").unwrap_or(0) == 1 {
        WorldDepth::ThroughWalls
    } else {
        WorldDepth::Tested
    };
    let wires = crate::wires::nearest(camera, MAX_CABLE);
    if wires.is_empty() {
        return;
    }

    // 电缆：整批提交，容量不够引擎会整批拒掉，所以上面限了格数。
    let mut quads: Vec<WorldQuad> = Vec::with_capacity(wires.len() * 12);
    for wire in &wires {
        push_cable(&mut quads, wire, depth);
    }
    if !quads.is_empty() {
        let _ = event.draw.quads(&quads);
    }

    if !host.setting_bool("numbers").unwrap_or(true) {
        return;
    }
    let scale = match host.setting_choice("size").unwrap_or(1) {
        0 => 0.30,
        2 => 0.65,
        _ => 0.45,
    };
    // 近的写数字，远的只留电缆。
    for wire in wires.iter().take(MAX_NUMBERS) {
        let at = [
            wire.pos[0] as f64 + 0.5,
            wire.pos[1] as f64 + 0.30,
            wire.pos[2] as f64 + 0.5,
        ];
        let text = WorldText::new(at, wire.power.to_string(), text_color(wire.power), depth)
            .scale(scale)
            .scale_with_distance()
            .background();
        let _ = event.draw.text(&text);
    }
}

fn push_cable(quads: &mut Vec<WorldQuad>, wire: &Wire, depth: WorldDepth) {
    let (outer, core) = colors(wire.power);
    let x = wire.pos[0] as f64;
    let y = wire.pos[1] as f64;
    let z = wire.pos[2] as f64;
    let (cx, cz) = (x + 0.5, z + 0.5);

    // 中心那一点：接头。
    hquad(quads, cx - NODE_OUTER, cx + NODE_OUTER, cz - NODE_OUTER, cz + NODE_OUTER, y + Y_OUTER, outer, depth);
    hquad(quads, cx - NODE_CORE, cx + NODE_CORE, cz - NODE_CORE, cz + NODE_CORE, y + Y_CORE, core, depth);

    // 四个方向：北 东 南 西，只铺自己这半格，另一半由邻居铺。
    // 北：z 从方块边到中心。
    if wire.sides[0] > 0 {
        hquad(quads, cx - OUTER_HALF, cx + OUTER_HALF, z, cz, y + Y_OUTER, outer, depth);
        hquad(quads, cx - CORE_HALF, cx + CORE_HALF, z, cz, y + Y_CORE, core, depth);
        if wire.sides[0] == 2 {
            vquad_z(quads, cx, OUTER_HALF, z, y + Y_OUTER, y + 1.0, outer, depth);
            vquad_z(quads, cx, CORE_HALF, z - RISER_OUT, y + Y_OUTER, y + 1.0, core, depth);
        }
    }
    // 南。
    if wire.sides[2] > 0 {
        hquad(quads, cx - OUTER_HALF, cx + OUTER_HALF, cz, z + 1.0, y + Y_OUTER, outer, depth);
        hquad(quads, cx - CORE_HALF, cx + CORE_HALF, cz, z + 1.0, y + Y_CORE, core, depth);
        if wire.sides[2] == 2 {
            vquad_z(quads, cx, OUTER_HALF, z + 1.0, y + Y_OUTER, y + 1.0, outer, depth);
            vquad_z(quads, cx, CORE_HALF, z + 1.0 + RISER_OUT, y + Y_OUTER, y + 1.0, core, depth);
        }
    }
    // 西：x 从方块边到中心。
    if wire.sides[3] > 0 {
        hquad(quads, x, cx, cz - OUTER_HALF, cz + OUTER_HALF, y + Y_OUTER, outer, depth);
        hquad(quads, x, cx, cz - CORE_HALF, cz + CORE_HALF, y + Y_CORE, core, depth);
        if wire.sides[3] == 2 {
            vquad_x(quads, cz, OUTER_HALF, x, y + Y_OUTER, y + 1.0, outer, depth);
            vquad_x(quads, cz, CORE_HALF, x - RISER_OUT, y + Y_OUTER, y + 1.0, core, depth);
        }
    }
    // 东。
    if wire.sides[1] > 0 {
        hquad(quads, cx, x + 1.0, cz - OUTER_HALF, cz + OUTER_HALF, y + Y_OUTER, outer, depth);
        hquad(quads, cx, x + 1.0, cz - CORE_HALF, cz + CORE_HALF, y + Y_CORE, core, depth);
        if wire.sides[1] == 2 {
            vquad_x(quads, cz, OUTER_HALF, x + 1.0, y + Y_OUTER, y + 1.0, outer, depth);
            vquad_x(quads, cz, CORE_HALF, x + 1.0 + RISER_OUT, y + Y_OUTER, y + 1.0, core, depth);
        }
    }
}

/// 平铺的一条：x0..x1 乘 z0..z1，高度 `y`。
fn hquad(
    quads: &mut Vec<WorldQuad>,
    x0: f64,
    x1: f64,
    z0: f64,
    z1: f64,
    y: f64,
    color: u32,
    depth: WorldDepth,
) {
    quads.push(WorldQuad::new(
        [
            [x0, y, z0],
            [x0, y, z1],
            [x1, y, z1],
            [x1, y, z0],
        ],
        color,
        depth,
    ));
}

/// 竖着贴在 z 平面的那条：沿 x 方向宽 `half`，y0 到 y1。
fn vquad_z(
    quads: &mut Vec<WorldQuad>,
    cx: f64,
    half: f64,
    z: f64,
    y0: f64,
    y1: f64,
    color: u32,
    depth: WorldDepth,
) {
    quads.push(WorldQuad::new(
        [
            [cx - half, y0, z],
            [cx - half, y1, z],
            [cx + half, y1, z],
            [cx + half, y0, z],
        ],
        color,
        depth,
    ));
}

/// 竖着贴在 x 平面的那条：沿 z 方向宽 `half`，y0 到 y1。
fn vquad_x(
    quads: &mut Vec<WorldQuad>,
    cz: f64,
    half: f64,
    x: f64,
    y0: f64,
    y1: f64,
    color: u32,
    depth: WorldDepth,
) {
    quads.push(WorldQuad::new(
        [
            [x, y0, cz - half],
            [x, y1, cz - half],
            [x, y1, cz + half],
            [x, y0, cz + half],
        ],
        color,
        depth,
    ));
}

/// 一格的两种颜色：外层包边、内层线芯。0 级压成暗红，1 级以上越亮越红。
fn colors(power: u8) -> (u32, u32) {
    if power == 0 {
        return (0xFF3A_0C0C, 0xFF7E_2222);
    }
    let t = power.min(15) as f32 / 15.0;
    let outer = mix(0x00_86_10_10, 0x00_BE_18_18, t);
    let core = mix(0x00_E0_28_28, 0x00_FF_44_44, t);
    (0xFF00_0000 | outer, 0xFF00_0000 | core)
}

/// 数字：0 级用浅灰，通电的用白字（和参考图一致，白字压在深色底上）。
fn text_color(power: u8) -> u32 {
    if power == 0 {
        0xFFD0_D0D0
    } else {
        0xFFFF_FFFF
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let x = ((a >> shift) & 0xFF) as f32;
        let y = ((b >> shift) & 0xFF) as f32;
        ((x + (y - x) * t).round() as u32).min(0xFF) << shift
    };
    channel(16) | channel(8) | channel(0)
}
