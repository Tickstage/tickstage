//! 2D 叠层绘制：矩形、点阵文字（带阴影）、血条。坐标为像素，左上为原点。

use studio_render::Image;

use crate::hud_font::GLYPHS;

pub struct Canvas<'a> {
    pub img: &'a mut Image,
    /// 以 720p 为基准的缩放。
    pub k: f32,
}

impl<'a> Canvas<'a> {
    pub fn new(img: &'a mut Image) -> Self {
        let k = img.height as f32 / 720.0;
        Canvas { img, k }
    }
    pub fn w(&self) -> f32 {
        self.img.width as f32
    }
    pub fn h(&self) -> f32 {
        self.img.height as f32
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let (iw, ih) = (self.img.width as i32, self.img.height as i32);
        let x0 = x.round().max(0.0) as i32;
        let y0 = y.round().max(0.0) as i32;
        let x1 = ((x + w).round() as i32).min(iw);
        let y1 = ((y + h).round() as i32).min(ih);
        let a = c[3].clamp(0.0, 1.0);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = ((yy * iw + xx) * 4) as usize;
                for ch in 0..3 {
                    let d = self.img.data[i + ch] as f32 / 255.0;
                    self.img.data[i + ch] = ((d * (1.0 - a) + c[ch] * a).clamp(0.0, 1.0) * 255.0) as u8;
                }
            }
        }
    }

    pub fn text_width(&self, s: &str, size: f32) -> f32 {
        s.chars().count() as f32 * 6.0 * size * self.k
    }

    /// `size` 为点阵像素放大倍数（720p 基准）。
    pub fn text(&mut self, x: f32, y: f32, s: &str, size: f32, c: [f32; 4]) {
        let px = (size * self.k).max(1.0);
        let shadow = [0.0, 0.0, 0.0, c[3] * 0.65];
        self.text_raw(x + px * 0.6, y + px * 0.6, s, px, shadow);
        self.text_raw(x, y, s, px, c);
    }

    fn text_raw(&mut self, x: f32, y: f32, s: &str, px: f32, c: [f32; 4]) {
        let mut cx = x;
        for ch in s.chars() {
            let up = ch.to_ascii_uppercase();
            if let Some((_, rows)) = GLYPHS.iter().find(|(g, _)| *g == up) {
                for (ry, bits) in rows.iter().enumerate() {
                    for bx in 0..5 {
                        if bits & (1 << (4 - bx)) != 0 {
                            self.rect(cx + bx as f32 * px, y + ry as f32 * px, px, px, c);
                        }
                    }
                }
            } else if ch != ' ' {
                self.rect(cx + px, y + 2.0 * px, 3.0 * px, 3.0 * px, [c[0], c[1], c[2], c[3] * 0.5]);
            }
            cx += 6.0 * px;
        }
    }

    /// 粗线段；`dash > 0` 时按该像素长度虚线（720p 基准）。
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: [f32; 4], dash: f32) {
        let k = self.k;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1.0 {
            return;
        }
        let step = (k * 1.5).max(1.0);
        let n = (len / step).ceil() as i32;
        let wd = width * k;
        for i in 0..=n {
            let s = i as f32 * step;
            if dash > 0.0 && ((s / (dash * k)) as i32) % 2 == 1 {
                continue;
            }
            let u = s / len;
            self.rect(x0 + dx * u - wd * 0.5, y0 + dy * u - wd * 0.5, wd, wd, c);
        }
    }

    /// 以 (cx, y) 为上沿中点的带底色文字标签，返回标签高度。
    pub fn tag(&mut self, cx: f32, y: f32, s: &str, size: f32, fg: [f32; 4], bg: [f32; 4]) -> f32 {
        let k = self.k;
        let tw = self.text_width(s, size);
        let h = 7.0 * size * k + 8.0 * k;
        let x = (cx - tw * 0.5).clamp(4.0 * k, (self.w() - tw - 4.0 * k).max(4.0 * k));
        self.rect(x - 5.0 * k, y, tw + 10.0 * k, h, bg);
        self.text(x, y + 4.0 * k, s, size, fg);
        h
    }

    pub fn bar(&mut self, x: f32, y: f32, w: f32, h: f32, frac: f32, ghost: f32, c: [f32; 3]) {
        let k = self.k;
        self.rect(x - k, y - k, w + 2.0 * k, h + 2.0 * k, [0.0, 0.0, 0.0, 0.55]);
        self.rect(x, y, w, h, [0.12, 0.12, 0.15, 0.75]);
        if ghost > frac {
            self.rect(x + w * frac, y, w * (ghost - frac).min(1.0 - frac), h, [1.0, 0.95, 0.8, 0.55]);
        }
        self.rect(x, y, w * frac.clamp(0.0, 1.0), h, [c[0], c[1], c[2], 0.95]);
        self.rect(x, y, w * frac.clamp(0.0, 1.0), h * 0.35, [1.0, 1.0, 1.0, 0.18]);
    }
}
