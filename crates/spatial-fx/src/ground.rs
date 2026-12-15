//! 地表高度采样。贴花只依赖这个 trait，渲染端可用真实方块世界实现它。

use crate::error::{Check, FxError, FxErrorCode, FxResult};
use serde::{Deserialize, Serialize};

/// 地表高度场。
pub trait Ground {
    /// `(x, z)` 处可站立表面的顶面高度；`None` 表示没有地面（虚空/洞），贴花在此处被裁掉。
    fn height_at(&self, x: f64, z: f64) -> Option<f64>;

    /// 高度不连续线的网格间距（方块世界为 1.0：每列顶面平整，列与列之间可能是台阶）。
    /// 贴花会沿这些网格线切开三角形，保证每块三角形只落在一列上，从而不会跨高差悬空。
    /// 返回 `None` 表示连续地形（只按 `max_edge` 和高度误差细分）。
    fn column_size(&self) -> Option<f64> {
        Some(1.0)
    }
}

/// 平地。
#[derive(Clone, Copy, Debug)]
pub struct FlatGround {
    pub y: f64,
}

impl Ground for FlatGround {
    fn height_at(&self, _x: f64, _z: f64) -> Option<f64> {
        Some(self.y)
    }
    fn column_size(&self) -> Option<f64> {
        None
    }
}

/// 连续平面斜坡 `y = y0 + slope_x * x + slope_z * z`。
#[derive(Clone, Copy, Debug)]
pub struct PlaneGround {
    pub y0: f64,
    pub slope_x: f64,
    pub slope_z: f64,
}

impl Ground for PlaneGround {
    fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        Some(self.y0 + self.slope_x * x + self.slope_z * z)
    }
    fn column_size(&self) -> Option<f64> {
        None
    }
}

/// 闭包高度场（测试或渲染端快速接入用）。
pub struct FnGround<F: Fn(f64, f64) -> Option<f64>> {
    pub f: F,
    pub column: Option<f64>,
}

impl<F: Fn(f64, f64) -> Option<f64>> Ground for FnGround<F> {
    fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        (self.f)(x, z)
    }
    fn column_size(&self) -> Option<f64> {
        self.column
    }
}

/// 方块列地形：每个整数列 `(floor(x), floor(z))` 一个顶面高度。
#[derive(Clone, Debug)]
pub struct ColumnGround {
    pub base: Option<f64>,
    pub regions: Vec<GroundRegion>,
}

impl Ground for ColumnGround {
    fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        let cx = x.floor() + 0.5;
        let cz = z.floor() + 0.5;
        let mut h = self.base;
        // 后写覆盖先写。
        for r in &self.regions {
            if cx >= r.min[0] && cx < r.max[0] && cz >= r.min[1] && cz < r.max[1] {
                h = r.top;
            }
        }
        h
    }
}

/// 场景文件里的地面描述（仅用于样例/预览/测试；接入时由渲染端提供真实世界的 [`Ground`]）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum GroundConfig {
    Flat {
        y: f64,
    },
    #[serde(rename_all = "camelCase")]
    Plane {
        y0: f64,
        slope_x: f64,
        slope_z: f64,
    },
    /// 方块列：`base` 为默认顶面（`null` = 虚空），`regions` 按顺序覆盖矩形范围内列的顶面。
    Blocks {
        base: Option<f64>,
        #[serde(default)]
        regions: Vec<GroundRegion>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundRegion {
    /// `[x, z]` 最小角（含）。
    pub min: [f64; 2],
    /// `[x, z]` 最大角（不含）。
    pub max: [f64; 2],
    /// 列顶面高度；`null` 表示挖空。
    pub top: Option<f64>,
}

impl GroundConfig {
    pub fn validate(&self, path: &str) -> FxResult<()> {
        let c = Check { path };
        match self {
            GroundConfig::Flat { y } => c.range("y", *y, -4096.0, 4096.0),
            GroundConfig::Plane {
                y0,
                slope_x,
                slope_z,
            } => {
                c.range("y0", *y0, -4096.0, 4096.0)?;
                c.range("slopeX", *slope_x, -8.0, 8.0)?;
                c.range("slopeZ", *slope_z, -8.0, 8.0)
            }
            GroundConfig::Blocks { base, regions } => {
                if let Some(b) = base {
                    c.range("base", *b, -4096.0, 4096.0)?;
                }
                if regions.len() > 4096 {
                    return Err(FxError::new(
                        FxErrorCode::LimitExceeded,
                        c.child("regions"),
                        "at most 4096 regions",
                    ));
                }
                for (i, r) in regions.iter().enumerate() {
                    let rp = c.child(&format!("regions[{i}]"));
                    let rc = Check { path: &rp };
                    for k in 0..2 {
                        rc.range(&format!("min[{k}]"), r.min[k], -4096.0, 4096.0)?;
                        rc.range(&format!("max[{k}]"), r.max[k], -4096.0, 4096.0)?;
                        rc.order("max", r.min[k], r.max[k], "region min/max")?;
                    }
                    if let Some(t) = r.top {
                        rc.range("top", t, -4096.0, 4096.0)?;
                    }
                }
                Ok(())
            }
        }
    }

    pub fn build(&self) -> Box<dyn Ground + Send + Sync> {
        match self {
            GroundConfig::Flat { y } => Box::new(FlatGround { y: *y }),
            GroundConfig::Plane {
                y0,
                slope_x,
                slope_z,
            } => Box::new(PlaneGround {
                y0: *y0,
                slope_x: *slope_x,
                slope_z: *slope_z,
            }),
            GroundConfig::Blocks { base, regions } => Box::new(ColumnGround {
                base: *base,
                regions: regions.clone(),
            }),
        }
    }
}
