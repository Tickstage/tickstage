//! Paper TextDisplay。每个实体只保留当前一张小纹理，深度由场景相机决定。
//! 使用导演自己的点阵和补充的动作字形，不加载游戏字体。
use crate::math::{add, mul, V3};
use crate::replay::{ActorDef, ReplayIndex, Sample};
use std::collections::HashMap;
use studio_render::{ExtMeshData, Image, Renderer, TextureId};
type Ink = [u8; 3];
const GREY: Ink = [170; 3];
const WHITE: Ink = [255; 3];
const GOLD: Ink = [255, 170, 0];
const PINK: Ink = [255, 85, 255];
const RED: Ink = [255, 85, 85];
const GREEN: Ink = [85, 255, 85];
const YELLOW: Ink = [255, 255, 85];
const DARK: Ink = [85; 3];
const MAX_WIDTH: usize = 240;
const WIDTH: usize = MAX_WIDTH + 4;
const HEIGHT: usize = 64;
const UNIT: f32 = 0.025;

#[derive(Default, Debug, PartialEq)]
struct Line(Vec<(char, Ink, bool)>);
impl Line {
    fn text(&mut self, s: &str, ink: Ink, bold: bool) {
        self.0
            .extend(s.chars().take(MAX_WIDTH).map(|ch| (ch, ink, bold)));
    }
    fn bar(&mut self, n: usize, f: f32, ink: Ink) {
        let k = (f.clamp(0., 1.) * n as f32).round() as usize;
        for i in 0..n {
            self.0.push(('|', if i < k { ink } else { DARK }, false));
        }
    }
    fn width(&self) -> usize {
        self.0
            .iter()
            .map(|&(ch, _, bold)| advance(ch) + bold as usize)
            .sum()
    }
}

fn advance(ch: char) -> usize {
    match ch {
        '|' => 2,
        'i' | 'l' | '.' | ':' | '!' | ',' => 3,
        'I' | ' ' | 't' => 4,
        'f' | 'r' | '(' | ')' => 5,
        '«' | '»' => 6,
        _ if !ch.is_ascii() => 10,
        _ => 6,
    }
}

fn content(ix: &ReplayIndex, t: f64, actor: &ActorDef, s: &Sample) -> Vec<Line> {
    let mut title = Line::default();
    let team = match actor.team.as_str() {
        "party" | "keepers" => [85, 255, 255],
        "colossus" => PINK,
        "bramble" => GREEN,
        "moths" => GREY,
        _ => GOLD,
    };
    title.text(
        if actor.name.is_empty() {
            &actor.id
        } else {
            &actor.name
        },
        team,
        true,
    );
    if let Some(phase) = s.extra.get("phase").and_then(|v| v.as_str()) {
        title.text(&format!(" «{phase}»"), GREY, false);
    }
    let mut hp = Line::default();
    let f = s.hp / s.max_hp.max(1.);
    hp.bar(
        12,
        f,
        if f > 0.5 {
            GREEN
        } else if f > 0.25 {
            YELLOW
        } else {
            RED
        },
    );
    hp.text(&format!(" {:.0}", s.hp), WHITE, false);
    hp.text(&format!("/{:.0}", s.max_hp), GREY, false);
    if let Some(n) = s
        .extra
        .get("shield")
        .and_then(|v| v.as_f64())
        .filter(|n| *n > 0.)
    {
        hp.text(&format!(" +{n:.0}"), [85, 255, 255], false);
    }
    let mut action = Line::default();
    let (label, ink, bold) = match s.action {
        "move" => ("移动", GREY, false),
        "cast" => ("前摇", GOLD, false),
        "charge" => ("蓄力", PINK, false),
        "release" => ("释放", RED, false),
        "recover" => ("硬直", GREY, false),
        "stunned" => ("眩晕", YELLOW, false),
        "transition" => ("转阶段", WHITE, false),
        "dead" => ("倒下", DARK, false),
        _ => ("待机", GREY, false),
    };
    action.text(label, ink, bold);
    if !matches!(s.action, "idle" | "move") && s.alive {
        if let Some(key) = s.extra.get("ability").and_then(|v| v.as_str()) {
            for word in key.split('_') {
                let mut chars = word.chars();
                if let Some(first) = chars.next() {
                    action.text(
                        &format!(" {}{}", first.to_uppercase(), chars.as_str()),
                        WHITE,
                        false,
                    );
                }
            }
            if let Some(p) = s.extra.get("progress").and_then(|v| v.as_f64()) {
                action.text(" ", WHITE, false);
                action.bar(8, p as f32, if s.action == "charge" { PINK } else { GOLD });
            }
        }
    }
    let mut rows = vec![title, hp, action];
    let mut status = Line::default();
    if let Some(list) = s.extra.get("statuses").and_then(|v| v.as_array()) {
        for id in list.iter().filter_map(|v| v.as_str()).take(32) {
            if !status.0.is_empty() {
                status.text(" ", GREY, false);
            }
            status.text(id, GREY, false);
        }
    }
    for i in ix.events_in(t.floor() - 60., t.floor() + 1.).rev() {
        let e = &ix.events()[i];
        if e.tick > t {
            continue;
        }
        let (text, ttl, color) = match e.kind.as_str() {
            "hit" | "heal" if e.target.as_deref() == Some(&actor.id) => {
                let n = e.num("amount").unwrap_or(0.);
                if e.kind == "heal" {
                    (format!("+{n:.0}"), 14., GREEN)
                } else if e.extra.get("immune").and_then(|v| v.as_bool()) == Some(true) {
                    ("免疫".into(), 14., WHITE)
                } else {
                    (format!("-{n:.0}"), 14., RED)
                }
            }
            "phase" if e.actor.as_deref() == Some(&actor.id) => {
                (e.text("name").unwrap_or("").to_owned(), 60., PINK)
            }
            "interrupt" if e.actor.as_deref() == Some(&actor.id) => (
                format!("打断:{}", e.text("reason").unwrap_or("")),
                20.,
                YELLOW,
            ),
            _ => continue,
        };
        if t.floor() <= e.tick + ttl {
            if !status.0.is_empty() {
                status.text(" ", GREY, false);
            }
            status.text(&text, color, e.kind == "phase");
        }
        break;
    }
    if !status.0.is_empty() {
        rows.push(status);
    }
    // 宽度达到 TextDisplay 上限后优先从最近的空格换行。
    let mut wrapped = Vec::new();
    for mut line in rows {
        while line.width() > MAX_WIDTH && wrapped.len() < 5 {
            let mut width = 0;
            let end = line
                .0
                .iter()
                .take_while(|&&(c, _, b)| {
                    width += advance(c) + b as usize;
                    width <= MAX_WIDTH
                })
                .count();
            let split = line.0[..end]
                .iter()
                .rposition(|v| v.0 == ' ')
                .filter(|k| *k > 0)
                .unwrap_or(end);
            let mut rest = line.0.split_off(split);
            if rest.first().is_some_and(|x| x.0 == ' ') {
                rest.remove(0);
            }
            wrapped.push(line);
            line = Line(rest);
        }
        wrapped.push(line);
        if wrapped.len() == 6 {
            break;
        }
    }
    wrapped
}

fn glyph(ch: char) -> [u16; 9] {
    // 每行低位在右方。动作名称采用自绘的 9×9 笔画，英文与 HUD 使用相同的基线。
    let rows = match ch {
        '移' => {
            return [
                0x09c, 0x1a4, 0x0c8, 0x1fc, 0x0a8, 0x1dc, 0x19a, 0x084, 0x098,
            ]
        }
        '动' => {
            return [
                0x008, 0x1e8, 0x00e, 0x1f2, 0x092, 0x112, 0x166, 0x1ca, 0x034,
            ]
        }
        '前' => {
            return [
                0x084, 0x048, 0x1ff, 0x002, 0x1ea, 0x12a, 0x1ea, 0x122, 0x166,
            ]
        }
        '摇' => {
            return [
                0x087, 0x0b8, 0x1d5, 0x08a, 0x0be, 0x1c8, 0x0bf, 0x0aa, 0x1be,
            ]
        }
        '蓄' => {
            return [
                0x048, 0x1ff, 0x050, 0x1ff, 0x068, 0x1fa, 0x0fe, 0x092, 0x0fe,
            ]
        }
        '力' => {
            return [
                0x020, 0x020, 0x1fe, 0x022, 0x022, 0x042, 0x042, 0x082, 0x10c,
            ]
        }
        '释' => {
            return [
                0x1bf, 0x0d2, 0x1cc, 0x0b3, 0x1c8, 0x0be, 0x1c8, 0x1bf, 0x088,
            ]
        }
        '放' => {
            return [
                0x090, 0x020, 0x1fe, 0x094, 0x0d4, 0x0a8, 0x0a8, 0x154, 0x123,
            ]
        }
        '硬' => {
            return [
                0x1ff, 0x088, 0x0be, 0x16a, 0x17e, 0x16a, 0x1fe, 0x014, 0x023,
            ]
        }
        '直' => {
            return [
                0x010, 0x1ff, 0x010, 0x0fe, 0x082, 0x0fe, 0x082, 0x0fe, 0x1ff,
            ]
        }
        '眩' => {
            return [
                0x008, 0x1ff, 0x108, 0x1d2, 0x11c, 0x1c8, 0x112, 0x1ff, 0x002,
            ]
        }
        '晕' => {
            return [
                0x0fe, 0x082, 0x0fe, 0x1ff, 0x121, 0x0fe, 0x050, 0x1ff, 0x010,
            ]
        }
        '转' => {
            return [
                0x088, 0x1be, 0x108, 0x1ff, 0x090, 0x1de, 0x084, 0x098, 0x084,
            ]
        }
        '阶' => {
            return [
                0x1c8, 0x154, 0x16a, 0x0c1, 0x154, 0x154, 0x194, 0x124, 0x144,
            ]
        }
        '段' => {
            return [
                0x05c, 0x18c, 0x10a, 0x1b1, 0x11e, 0x192, 0x10c, 0x1d4, 0x123,
            ]
        }
        '倒' => {
            return [
                0x0fa, 0x092, 0x092, 0x1fa, 0x0aa, 0x0fa, 0x0aa, 0x0fa, 0x086,
            ]
        }
        '下' => {
            return [
                0x000, 0x1ff, 0x020, 0x030, 0x028, 0x024, 0x020, 0x020, 0x020,
            ]
        }
        '待' => {
            return [
                0x088, 0x13e, 0x088, 0x13f, 0x084, 0x1bf, 0x094, 0x084, 0x08c,
            ]
        }
        '机' => {
            return [
                0x09c, 0x094, 0x1d4, 0x094, 0x1d4, 0x1b4, 0x094, 0x0a5, 0x0c3,
            ]
        }
        '打' => {
            return [
                0x080, 0x0bf, 0x1c8, 0x088, 0x0c8, 0x188, 0x088, 0x088, 0x198,
            ]
        }
        '断' => {
            return [
                0x103, 0x1bc, 0x150, 0x1ff, 0x152, 0x1b2, 0x152, 0x1d2, 0x022,
            ]
        }
        '免' => {
            return [
                0x040, 0x078, 0x088, 0x0fe, 0x092, 0x0fe, 0x028, 0x049, 0x187,
            ]
        }
        '疫' => {
            return [
                0x008, 0x0ff, 0x15c, 0x054, 0x163, 0x05e, 0x054, 0x088, 0x133,
            ]
        }
        'a' => [0, 0, 14, 1, 15, 17, 15],
        'b' => [16, 16, 30, 17, 17, 17, 30],
        'c' => [0, 0, 15, 16, 16, 16, 15],
        'd' => [1, 1, 15, 17, 17, 17, 15],
        'e' => [0, 0, 14, 17, 31, 16, 15],
        'f' => [3, 4, 4, 15, 4, 4, 4],
        'g' => [0, 15, 17, 17, 15, 1, 14],
        'h' => [16, 16, 30, 17, 17, 17, 17],
        'i' => [1, 0, 1, 1, 1, 1, 1],
        'j' => [2, 0, 2, 2, 2, 18, 12],
        'k' => [16, 16, 18, 20, 24, 20, 18],
        'l' => [2, 2, 2, 2, 2, 2, 1],
        'm' => [0, 0, 26, 21, 21, 17, 17],
        'n' => [0, 0, 30, 17, 17, 17, 17],
        'o' => [0, 0, 14, 17, 17, 17, 14],
        'p' => [0, 30, 17, 17, 30, 16, 16],
        'q' => [0, 15, 17, 17, 15, 1, 1],
        'r' => [0, 0, 11, 12, 8, 8, 8],
        's' => [0, 0, 15, 16, 14, 1, 30],
        't' => [2, 2, 7, 2, 2, 2, 1],
        'u' => [0, 0, 17, 17, 17, 17, 15],
        'v' => [0, 0, 17, 17, 17, 10, 4],
        'w' => [0, 0, 17, 17, 21, 21, 10],
        'x' => [0, 0, 17, 10, 4, 10, 17],
        'y' => [0, 17, 17, 17, 15, 1, 14],
        'z' => [0, 0, 31, 2, 4, 8, 31],
        'I' => [7, 2, 2, 2, 2, 2, 7],
        '|' => [1; 7],
        ':' => [0, 1, 1, 0, 1, 1, 0],
        ' ' => [0; 7],
        '«' => [0, 0, 9, 18, 9, 0, 0],
        '»' => [0, 0, 18, 9, 18, 0, 0],
        _ => crate::hud_font::GLYPHS
            .iter()
            .find(|e| e.0 == ch)
            .map_or([31, 17, 21, 21, 21, 17, 31], |e| e.1),
    };
    let mut out = [0; 9];
    for (i, row) in rows.into_iter().enumerate() {
        out[i + 1] = u16::from(row);
    }
    out
}

fn paint(lines: &[Line]) -> (Image, usize, usize) {
    let width = (lines.iter().map(Line::width).max().unwrap_or(0) + 3).min(WIDTH);
    let height = (lines.len() * 10 + 2).min(HEIGHT);
    let mut image = Image::new(WIDTH as u32, HEIGHT as u32);
    for pixel in image.data.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[0, 0, 0, 96]);
    }
    for (row, line) in lines.iter().enumerate() {
        let mut x = width.saturating_sub(line.width()) / 2;
        for &(ch, color, bold) in &line.0 {
            let stride = advance(ch);
            let bits = glyph(ch);
            for shadow in [1, 0] {
                let rgb = color.map(|c| c >> (shadow * 2));
                for (i, pattern) in bits.iter().enumerate() {
                    for j in 0..stride - 1 {
                        if pattern & (1 << (stride - 2 - j)) == 0 {
                            continue;
                        }
                        for d in 0..=bold as usize {
                            let y = row * 10 + 1 + i + shadow;
                            let u = x + j + shadow + d;
                            if y < height && u < width {
                                let start = (y * WIDTH + u) * 4;
                                image.data[start..start + 4]
                                    .copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                            }
                        }
                    }
                }
            }
            x += stride + bold as usize;
        }
    }
    (image, width, height)
}

#[derive(Default)]
pub struct Cache(HashMap<usize, (Vec<Line>, TextureId, usize, usize)>);
impl Cache {
    pub fn plate(
        &mut self,
        renderer: &mut Renderer,
        ix: &ReplayIndex,
        a: usize,
        s: &Sample,
        t: f64,
        pos: V3,
        right: V3,
        up: V3,
    ) -> studio_render::Result<(ExtMeshData, TextureId)> {
        let lines = content(ix, t, &ix.actors()[a], s);
        if self.0.get(&a).is_none_or(|old| old.0 != lines) {
            let (image, w, h) = paint(&lines);
            let texture = match self.0.get(&a) {
                Some(entry) => {
                    renderer.update_texture(entry.1, &image.data)?;
                    entry.1
                }
                None => renderer.create_texture_from_image(&image)?,
            };
            self.0.insert(a, (lines, texture, w, h));
        }
        let (_, texture, w, h) = &self.0[&a];
        let (w, h) = (*w as f32, *h as f32);
        let mut mesh = ExtMeshData::new();
        for (u, v) in [(0., 1.), (1., 1.), (1., 0.), (0., 0.)] {
            let p = add(
                add(pos, mul(right, (u - 0.5) * w * UNIT)),
                mul(up, (1. - v) * h * UNIT),
            );
            mesh.push_vertex(p, [u * w / WIDTH as f32, v * h / HEIGHT as f32], [1.; 4]);
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3]);
        Ok((mesh, *texture))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn title_case_and_damage_are_independent_of_seek_order() {
        let scene = serde_json::json!({
            "format":"studio.replay","version":1,"id":"test","durationTicks":30,
            "actors":[{"id":"u","name":"East Light","team":"party"}],
            "frames":[{"tick":0,"actors":[{"id":"u","hp":4,"maxHp":9,"alive":true,
                "pos":[0,0,0],"yaw":0,"action":"move","statuses":["shield"]}]}],
            "events":[{"type":"hit","tick":3,"target":"u","amount":5}]
        });
        let ix = crate::replay::load_str(&scene.to_string()).unwrap();
        let at = |t| content(&ix, t, &ix.actors()[0], &ix.sample(0, t).unwrap());
        let text = |line: &Line| line.0.iter().map(|s| s.0).collect::<String>();
        let now = at(4.);
        assert_eq!(text(&now[0]), "East Light");
        assert_eq!(text(&now[2]), "移动");
        assert_eq!(text(&now[3]), "shield -5");
        assert_eq!(now[3].0.first().unwrap().1, GREY);
        assert_eq!(now[3].0.last().unwrap().1, RED);
        assert_eq!(text(&at(18.)[3]), "shield");
        assert_eq!(text(&at(2.)[3]), "shield");
        assert_eq!(now, at(4.));
        let (image, w, h) = paint(&now);
        assert!(w <= WIDTH && h <= HEIGHT);
        assert!(image.data.chunks_exact(4).any(|p| p[3] == 96));
    }
}
