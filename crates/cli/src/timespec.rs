//! 时间表达式：`80`（tick）、`80t`、`2.5s`（秒）、`50%`（时长比例）、`end`、`peak`（仅封面）。

use studio_core::TICKS_PER_SECOND;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeSpec {
    Tick(f64),
    Seconds(f64),
    Percent(f64),
    End,
}

impl TimeSpec {
    pub fn parse(s: &str) -> Result<Self, String> {
        let t = s.trim();
        let num = |v: &str| -> Result<f64, String> {
            let x: f64 = v
                .parse()
                .map_err(|_| format!("时间 {s:?} 无法解析（示例：80、80t、2.5s、50%、end）"))?;
            if !x.is_finite() || x < 0.0 {
                return Err(format!("时间 {s:?} 必须是非负有限数"));
            }
            Ok(x)
        };
        if t.eq_ignore_ascii_case("end") {
            Ok(Self::End)
        } else if let Some(v) = t.strip_suffix('%') {
            Ok(Self::Percent(num(v)?))
        } else if let Some(v) = t.strip_suffix('s') {
            Ok(Self::Seconds(num(v)?))
        } else if let Some(v) = t.strip_suffix('t') {
            Ok(Self::Tick(num(v)?))
        } else {
            Ok(Self::Tick(num(t)?))
        }
    }

    pub fn parse_list(s: &str) -> Result<Vec<Self>, String> {
        let v: Vec<_> = s
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(Self::parse)
            .collect::<Result<_, _>>()?;
        if v.is_empty() {
            return Err(format!("时间列表 {s:?} 为空"));
        }
        Ok(v)
    }

    /// 解析为 tick，超出 `[0, duration]` 报错。
    pub fn resolve(self, duration_ticks: u32) -> Result<f64, String> {
        let d = f64::from(duration_ticks);
        let t = match self {
            Self::Tick(t) => t,
            Self::Seconds(s) => s * f64::from(TICKS_PER_SECOND),
            Self::Percent(p) => d * p / 100.0,
            Self::End => d,
        };
        if t > d + 1e-9 {
            return Err(format!("时间 {t} tick 超出场景时长 {duration_ticks} tick"));
        }
        Ok(t.min(d))
    }
}

/// 默认条带时刻：把时长等分为 `n` 段，取各段中点（整数 tick）。
pub fn default_strip_ticks(duration_ticks: u32, n: u32) -> Vec<f64> {
    let n = n.max(1);
    (0..n)
        .map(|i| (u64::from(duration_ticks) * u64::from(2 * i + 1) / u64::from(2 * n)) as f64)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_resolves() {
        assert_eq!(TimeSpec::parse("80").unwrap().resolve(100).unwrap(), 80.0);
        assert_eq!(TimeSpec::parse("2.5s").unwrap().resolve(100).unwrap(), 50.0);
        assert_eq!(
            TimeSpec::parse("12.5t").unwrap().resolve(100).unwrap(),
            12.5
        );
        assert_eq!(TimeSpec::parse("50%").unwrap().resolve(240).unwrap(), 120.0);
        assert_eq!(TimeSpec::parse("end").unwrap().resolve(240).unwrap(), 240.0);
        assert!(TimeSpec::parse("101").unwrap().resolve(100).is_err());
        assert!(TimeSpec::parse("-1").is_err());
        assert!(TimeSpec::parse("abc").is_err());
        assert_eq!(TimeSpec::parse_list("0, 1s,end").unwrap().len(), 3);
    }

    #[test]
    fn default_strip() {
        assert_eq!(
            default_strip_ticks(240, 6),
            vec![20.0, 60.0, 100.0, 140.0, 180.0, 220.0]
        );
        assert_eq!(default_strip_ticks(1, 3), vec![0.0, 0.0, 0.0]);
    }
}
