
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use serde_json::{json, Value};
use studio_render::wgpu::AdapterInfo;

use super::{codec_name, RenderConfig, REPORT};
use crate::diag::{exit, Failure};
use crate::imaging::sha256_hex;

pub const FORMAT: u32 = 1;

const PIXEL_KEYS: &[(&str, &str)] = &[
    ("frameDigest", "/stats/frameDigest"),
    ("cover", "/stats/cover/sha256"),
    ("filmstrip", "/stats/filmstrip/sha256"),
];

pub fn program() -> &'static Value {
    static P: OnceLock<Value> = OnceLock::new();
    P.get_or_init(|| {
        let (sha, err) = match std::env::current_exe().and_then(std::fs::read) {
            Ok(bytes) => (Some(sha256_hex(&bytes)), None),
            Err(e) => (None, Some(format!("读取自身可执行文件失败: {:?}", e.kind()))),
        };
        let mut v = json!({
            "sha256": sha,
            "package": env!("CARGO_PKG_NAME"),
            "version": env!("CARGO_PKG_VERSION"),
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "target": format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        });
        if let Some(e) = err {
            v["unavailable"] = json!(e);
        }
        v
    })
}

fn adapter(info: Option<&AdapterInfo>) -> Value {
    let Some(i) = info else { return Value::Null };
    json!({
        "name": i.name,
        "backend": format!("{:?}", i.backend),
        "deviceType": format!("{:?}", i.device_type),
        "vendor": i.vendor,
        "device": i.device,
        "driver": i.driver,
        "driverInfo": i.driver_info,
    })
}

fn ffmpeg_versions() -> &'static (Option<String>, Option<String>) {
    static V: OnceLock<(Option<String>, Option<String>)> = OnceLock::new();
    V.get_or_init(|| {
        let bin = std::env::var_os("STUDIO_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
        let Ok(out) = Command::new(bin).arg("-version").output() else {
            return (None, None);
        };
        if !out.status.success() {
            return (None, None);
        }
        parse_ffmpeg_version(&String::from_utf8_lossy(&out.stdout))
    })
}

pub fn parse_ffmpeg_version(text: &str) -> (Option<String>, Option<String>) {
    let clean = |s: &str| (!s.is_empty() && !s.contains(['/', '\\'])).then(|| s.to_string());
    let ffmpeg = text
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("ffmpeg version "))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(clean);
    let avcodec = text
        .lines()
        .find_map(|l| l.trim_start().strip_prefix("libavcodec"))
        .and_then(|rest| rest.split('/').next())
        .map(|v| v.split_whitespace().collect::<String>())
        .and_then(|v| clean(&v));
    (ffmpeg, avcodec)
}

pub fn describe(cfg: &RenderConfig, info: Option<&AdapterInfo>) -> Value {
    let (ffmpeg, avcodec) = ffmpeg_versions();
    json!({
        "format": FORMAT,
        "program": program(),
        "adapter": adapter(info),
        "encoder": {
            "requested": codec_name(cfg.codec),
            "codec": Value::Null,
            "bitrateKbps": cfg.bitrate_kbps,
            "ffmpeg": ffmpeg,
            "libavcodec": avcodec,
        },
    })
}

fn at<'a>(r: &'a Value, ptr: &str) -> Option<&'a str> {
    r.pointer(ptr).and_then(Value::as_str)
}

pub fn drift(old: &Value, new: &Value) -> Option<Failure> {
    let old_digest = at(old, "/stats/frameDigest");
    if old_digest.is_some() && old_digest == at(new, "/stats/frameDigest") {
        return None;
    }
    let changed: Vec<&str> = PIXEL_KEYS
        .iter()
        .filter(|(_, p)| at(old, p).is_some() && at(old, p) != at(new, p))
        .map(|(k, _)| *k)
        .collect();
    let prog = |r: &Value| at(r, "/render/provenance/program/sha256").map(str::to_string);
    let adapter = |r: &Value| {
        at(r, "/render/provenance/adapter/name")
            .or_else(|| at(r, "/render/adapter"))
            .map(str::to_string)
    };
    let (old_prog, new_prog) = (prog(old), prog(new));
    let cause = match (&old_prog, &new_prog) {
        (None, _) => "旧报告未记录渲染程序指纹（早于 render.provenance 的版本），无法确认是同一渲染程序".to_string(),
        (Some(a), Some(b)) if a != b => format!("渲染程序已变（program.sha256 {} → {}）", short(a), short(b)),
        _ => format!(
            "渲染程序相同，画面仍不同：适配器 / 驱动不同或渲染不确定（适配器 {} → {}）",
            adapter(old).unwrap_or_else(|| "?".into()),
            adapter(new).unwrap_or_else(|| "?".into())
        ),
    };
    let what = if old_digest.is_none() {
        "旧报告没有逐帧摘要 stats.frameDigest，无法确认画面未变".to_string()
    } else {
        format!(
            "画面摘要不同（{}；frameDigest {} → {}）",
            changed.join("、"),
            at(old, "/stats/frameDigest").map_or("?".into(), short),
            at(new, "/stats/frameDigest").map_or("?".into(), short)
        )
    };
    let side = |r: &Value, p: &Option<String>| {
        json!({
            "frameDigest": at(r, "/stats/frameDigest"),
            "coverSha256": at(r, "/stats/cover/sha256"),
            "filmstripSha256": at(r, "/stats/filmstrip/sha256"),
            "programSha256": p,
            "adapter": adapter(r),
        })
    };
    let mut f = Failure::new(
        "output",
        exit::USAGE,
        "render_drift",
        format!("同一内容与设置的已有版本与本次渲染画面不同：{what}；{cause}。已保留旧版本，未换入"),
    )
    .hint("换一个 --out 目录（脚本 / 作品 id 输入也可用 --id）另存新版本比对；确认新画面后加 --replace 覆盖");
    if let Some(Value::Object(m)) = f.errors.first_mut() {
        m.insert("existing".into(), side(old, &old_prog));
        m.insert("rendered".into(), side(new, &new_prog));
        m.insert("changed".into(), json!(changed));
    }
    Some(f)
}

fn short(h: &str) -> String {
    h.chars().take(12).collect::<String>() + "…"
}

pub fn guard(final_dir: &Path, new: &Value, replace: bool) -> Result<(), Failure> {
    if replace {
        return Ok(());
    }
    let Ok(bytes) = std::fs::read(final_dir.join(REPORT)) else {
        return Ok(());
    };
    let Ok(old) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    if old.get("status").and_then(Value::as_str) != Some("preview") {
        return Ok(());
    }
    drift(&old, new).map_or(Ok(()), |mut f| {
        if let Some(Value::String(s)) = f.errors.first_mut().and_then(|e| e.get_mut("message")) {
            *s = format!("{}：{s}", final_dir.display());
        }
        Err(f)
    })
}
