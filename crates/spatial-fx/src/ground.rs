
use crate::error::{Check, FxError, FxErrorCode, FxResult};
use serde::{Deserialize, Serialize};

pub trait Ground {
    fn height_at(&self, x: f64, z: f64) -> Option<f64>;

    fn column_size(&self) -> Option<f64> {
        Some(1.0)
    }
}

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
        for r in &self.regions {
            if cx >= r.min[0] && cx < r.max[0] && cz >= r.min[1] && cz < r.max[1] {
                h = r.top;
            }
        }
        h
    }
}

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
    Blocks {
        base: Option<f64>,
        #[serde(default)]
        regions: Vec<GroundRegion>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundRegion {
    pub min: [f64; 2],
    pub max: [f64; 2],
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
