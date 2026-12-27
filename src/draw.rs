//! 画电缆与信号数字。
//!
//! 原版红石线的贴图是平铺的一张图，只贴在方块底下 1/16 的高度上（模型里
//! `from [0, 0.25, 0]`）。本包就在它上面一点点的位置铺一层自绘的四边形：
//!
//!   * 深红的"包边"（宽 0.30 格）在外、亮红的"线芯"（宽 0.17 格）在内，两层
//!     差不到 0.005 格高，既盖住原版那两像素宽的贴图，又有电缆的立体感；
//!   * 每格中心一个稍大的方接头，四个方向各铺半格，`up` 再补一段竖起来的线；
//!   * 通电越高越亮：0 级压成暗红，1 级从深红起步，一级一级变亮，15 级是鲜红。
//!
//! 数字是"躺"在电缆上的像素字：自带的 5×7 点阵按方块贴图的像素格铺成一片平贴
//! 在电缆面上的白色四边形（和参考图里印在红石上的 0/1 一样），不立起来。字的方向
//! 固定在世界里、不随镜头转动：沿红石线本身的走向摆正（东西向的线字沿 +X 读、
//! 南北向的线字旋转 90° 沿 +Z 读），居中钉在每格方块中心。

use mod_api::{ClientHost, SubmitCustomGeometryEvent, WorldDepth, WorldQuad};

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
/// 数字比线芯再高一层，平贴在电缆面上，不和线芯抢深度。
const Y_TEXT: f64 = Y_CORE + 0.0016;
/// 竖起来那一段往外挪一点，免得和横的贴在一起闪。
const RISER_OUT: f64 = 0.004;
/// 一格红石线最多画几个四边形（接头 2 + 四个方向各 4：平铺 2、往上连时再竖 2）。
const QUADS_PER_WIRE: usize = 18;
/// 一个数字最多用几个四边形（两位数字，各位拆成若干矩形块，留了富余）。
const QUADS_PER_NUMBER: usize = 16;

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
    // 每个视图的四边形容量是所有模组共用的（默认 4096），按剩下的额度安排要先画多少。
    let usage = event.draw.usage();
    let budget = usage.quad_capacity.saturating_sub(usage.quads) as usize;
    if budget < QUADS_PER_WIRE {
        return;
    }
    // 电缆最多先吃 3/4 的额度，剩下的留给最近几格线上的数字；电缆按实际画出来的四边形数
    // 动态收口（直线上一般 6 个，拐角多一点），比按最坏情况估能多画好几倍的红石线。
    let cable_budget = budget - budget / 4;
    let wires = crate::wires::nearest(camera, MAX_CABLE);
    if wires.is_empty() {
        return;
    }

    let mut quads: Vec<WorldQuad> = Vec::with_capacity((wires.len() * 6).min(cable_budget));
    for wire in &wires {
        let before = quads.len();
        push_cable(&mut quads, wire, depth);
        if quads.len() > cable_budget {
            // 这一格画不下就不画（不截半格），后面更远的也不看了。
            quads.truncate(before);
            break;
        }
    }
    if quads.is_empty() || event.draw.quads(&quads).is_err() {
        return;
    }
    let number_budget = budget.saturating_sub(quads.len());
    if !host.setting_bool("numbers").unwrap_or(true) || number_budget < QUADS_PER_NUMBER {
        return;
    }
    // 字号：每个字体像素占多少格（原版一个方块贴图 16 像素，1/16 就是一个贴图像素）。
    let pixel = match host.setting_choice("size").unwrap_or(1) {
        0 => 0.55 / 16.0,
        2 => 0.9 / 16.0,
        _ => 0.7 / 16.0,
    };
    let mut digits: Vec<WorldQuad> = Vec::with_capacity(number_budget.min(MAX_NUMBERS * 8));
    for wire in &wires {
        if digits.len() >= number_budget {
            break;
        }
        let before = digits.len();
        push_number(&mut digits, wire, pixel, depth);
        if digits.len() > number_budget {
            // 整个数字都放不下就停，不画半个字。
            digits.truncate(before);
            break;
        }
    }
    if !digits.is_empty() {
        let _ = event.draw.quads(&digits);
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

/// 5×7 点阵数字（0～9）。每一行 5 位，最高位是最左边那一列。
const DIGITS: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110], // 0
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110], // 1
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111], // 2
    [0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110], // 3
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010], // 4
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110], // 5
    [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110], // 6
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000], // 7
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110], // 8
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110], // 9
];

/// 把 7 行 5 位的点阵拆成尽量少的矩形（每块一个四边形），返回 (列起, 列止, 行起, 行止)，
/// 列止、行止都包含在内。
fn rects(rows: &[u8; 7]) -> Vec<(u8, u8, u8, u8)> {
    let mut used = [0u8; 7];
    let mut out = Vec::new();
    for r in 0..7u8 {
        for c in 0..5u8 {
            let bit = 1u8 << (4 - c);
            if rows[r as usize] & bit == 0 || used[r as usize] & bit != 0 {
                continue;
            }
            // 先往右扩到这一行连续的一段。
            let mut c1 = c;
            while c1 + 1 < 5 {
                let nb = 1u8 << (4 - (c1 + 1));
                if rows[r as usize] & nb != 0 && used[r as usize] & nb == 0 {
                    c1 += 1;
                } else {
                    break;
                }
            }
            let mut mask = 0u8;
            for cc in c..=c1 {
                mask |= 1u8 << (4 - cc);
            }
            // 再往下扩：下面每一行这一整段都得是点、且还没被占。
            let mut r1 = r;
            while r1 + 1 < 7 {
                let nr = (r1 + 1) as usize;
                if rows[nr] & mask == mask && used[nr] & mask == 0 {
                    r1 += 1;
                } else {
                    break;
                }
            }
            for rr in r..=r1 {
                used[rr as usize] |= mask;
            }
            out.push((c, c1, r, r1));
        }
    }
    out
}

/// 把一格红石线的信号值（0～15）作为平贴的白色像素字铺在电缆接头上。
///
/// 数字平躺、钉在方块中心，朝向固定在世界坐标里：有东西向连接就顺着 X 轴摆
/// （字顶朝北、从左往西读到东）；否则（南北向的线或孤立的点）旋转 90° 顺着 Z 轴摆
/// （字顶朝东、从北往南读）。和镜头位置无关，转视角时数字不会跟着转。
fn push_number(quads: &mut Vec<WorldQuad>, wire: &Wire, pixel: f64, depth: WorldDepth) {
    let power = wire.power.min(15);
    let tens = power / 10;
    let ones = power % 10;
    let glyphs: [u8; 2] = if tens > 0 { [tens, ones] } else { [ones, 0] };
    let count: usize = if tens > 0 { 2 } else { 1 };
    // 一位宽 5、两位宽 11（中间空 1 列）。
    let width_px = 6.0 * count as f64 - 1.0;
    let half = width_px / 2.0;

    let cx = wire.pos[0] as f64 + 0.5;
    let cz = wire.pos[2] as f64 + 0.5;
    let y = wire.pos[1] as f64 + Y_TEXT;

    // sides: [north, east, south, west]，0=无连接。
    let east_west = wire.sides[1] > 0 || wire.sides[3] > 0;
    let (ux, uz, rx, rz) = if east_west {
        // 沿 X 轴：上=北(-Z)，右=东(+X)。
        (0.0, -1.0, 1.0, 0.0)
    } else {
        // 沿 Z 轴：上=东(+X)，右=南(+Z)。
        (1.0, 0.0, 0.0, 1.0)
    };

    let corner = |dx: f64, du: f64| -> [f64; 3] {
        [cx + (rx * dx + ux * du) * pixel, y, cz + (rz * dx + uz * du) * pixel]
    };

    for g in 0..count {
        let glyph = &DIGITS[glyphs[g] as usize];
        let x0 = g as f64 * 6.0 - half;
        for (c0, c1, r0, r1) in rects(glyph) {
            // 像素列 c 的中心在 c + 0.5；行 0 在最上面，对应"上"方向 +3 格像素。
            let dx0 = x0 + c0 as f64 - 0.5;
            let dx1 = x0 + c1 as f64 + 0.5;
            let du_hi = 3.5 - r0 as f64;
            let du_lo = 3.5 - (r1 as f64 + 1.0);
            quads.push(WorldQuad::new(
                [
                    corner(dx0, du_hi),
                    corner(dx0, du_lo),
                    corner(dx1, du_lo),
                    corner(dx1, du_hi),
                ],
                0xFFFF_FFFF,
                depth,
            ));
        }
    }
}

/// 一格的两种颜色：外层包边、内层线芯。
///
/// 参考图那套"越通电越亮"的观感：0 级是很暗的暗红，1 级从深红起步，之后每级都
/// 明显亮一截，15 级是鲜红。外层包边按内层同比例压暗，整条线一起渐变。
fn colors(power: u8) -> (u32, u32) {
    let g = if power == 0 {
        0.26
    } else {
        let t = (power.min(15) as f32 - 1.0) / 14.0;
        0.36 + 0.64 * t.powf(0.9)
    };
    let r = (255.0 * g).round().clamp(0.0, 255.0) as u32;
    let gr = (70.0 * g).round().clamp(0.0, 255.0) as u32;
    let b = (56.0 * g).round().clamp(0.0, 255.0) as u32;
    let core = 0xFF00_0000 | (r << 16) | (gr << 8) | b;
    let outer = 0xFF00_0000
        | ((r * 55 / 100) << 16)
        | ((gr * 55 / 100) << 8)
        | (b * 55 / 100);
    (outer, core)
}