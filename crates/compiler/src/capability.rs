use crate::{CompileError, Result, TargetId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use tickstage_project::Source;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityLevel {
    Exact,
    Baked,
    Approximate,
    Unsupported,
    PreviewOnly,
}

impl CapabilityLevel {
    pub fn action(self) -> Option<&'static str> {
        match self {
            Self::Exact | Self::Baked | Self::PreviewOnly => None,
            Self::Approximate => Some("approximate"),
            Self::Unsupported => Some("omit"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FeatureSpec {
    pub id: &'static str,
    pub target: TargetId,
    pub level: CapabilityLevel,
    pub summary: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub asset_kind: String,
    pub asset_id: String,
    pub file: String,
    pub pointer: String,
    pub logical: String,
}
impl Track {
    pub fn new(kind: &str, id: &str, logical: &str, source: Source) -> Self {
        Self {
            asset_kind: kind.into(),
            asset_id: id.into(),
            file: source.file,
            pointer: source.pointer,
            logical: logical.into(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Acceptance {
    pub feature: String,
    pub action: String,
    pub reason: String,
}
pub type AcceptedSet = BTreeMap<String, Acceptance>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Exported,
    Baked,
    Approximated,
    Omitted,
    Blocked,
    PreviewOnly,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Occurrence {
    #[serde(flatten)]
    pub track: Track,
    pub feature: String,
    pub level: CapabilityLevel,
    pub decision: Decision,
    pub reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackDisposition {
    #[serde(flatten)]
    pub track: Track,
    pub features: Vec<String>,
    pub decision: Decision,
    pub reason: Option<String>,
}

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetAnalysis {
    pub occurrences: Vec<Occurrence>,
    pub dispositions: Vec<TrackDisposition>,
    pub warnings: Vec<Value>,
    pub errors: Vec<CompileError>,
    pub accept_template: Vec<String>,
}

impl TargetAnalysis {
    pub fn record(&mut self, track: &Track, feature: &str) {
        self.dispositions.push(TrackDisposition {
            track: track.clone(),
            features: vec![feature.into()],
            decision: Decision::Blocked,
            reason: None,
        });
    }
    pub fn blocked(&self) -> bool {
        !self.errors.is_empty()
            || self
                .dispositions
                .iter()
                .any(|d| d.decision == Decision::Blocked)
    }
}

// The list comes from the project frontend, independently of backend traversal.
pub fn check_coverage(tracks: &[Track], dispositions: &[TrackDisposition]) -> Result<()> {
    let mut pending: BTreeSet<_> = tracks.iter().collect();
    if pending.len() != tracks.len() {
        return Err(CompileError::new(
            "unaccounted_track",
            "duplicate inventory key",
        ));
    }
    for d in dispositions {
        if d.features.is_empty() || !pending.remove(&d.track) {
            return Err(CompileError::new(
                "unaccounted_track",
                format!(
                    "missing feature, duplicate or unknown track {}",
                    d.track.logical
                ),
            )
            .at(&d.track));
        }
    }
    if let Some(t) = pending.first() {
        return Err(CompileError::new("unaccounted_track", &t.logical).at(t));
    }
    Ok(())
}

pub struct CapabilityRegistry {
    target: TargetId,
    specs: BTreeMap<&'static str, &'static FeatureSpec>,
}
impl CapabilityRegistry {
    pub fn new(target: TargetId, specs: &'static [FeatureSpec]) -> Self {
        Self {
            target,
            specs: specs.iter().map(|s| (s.id, s)).collect(),
        }
    }
    pub fn level(&self, id: &str) -> Result<CapabilityLevel> {
        if let Some(s) = self.specs.get(id).filter(|s| s.target == self.target) {
            Ok(s.level)
        } else if id.strip_prefix("layer.").is_some_and(|k| !k.is_empty())
            && self.specs.contains_key("layer.model")
        {
            Ok(CapabilityLevel::Unsupported)
        } else {
            Err(CompileError::new("unknown_feature", id))
        }
    }
    pub fn evaluate(
        &self,
        tracks: &[Track],
        analysis: &mut TargetAnalysis,
        accept: &[Acceptance],
    ) -> Result<AcceptedSet> {
        check_coverage(tracks, &analysis.dispositions)?;
        analysis.occurrences.clear();
        let mut accepted = AcceptedSet::new();
        for a in accept {
            let level = self.level(&a.feature)?;
            let reason = a.reason.trim();
            if level.action() != Some(&a.action)
                || !studio_delivery::capability::valid_reason(reason)
                || accepted.insert(a.feature.clone(), a.clone()).is_some()
            {
                return Err(CompileError::new(
                    "invalid_value",
                    format!(
                        "invalid or duplicate acceptance for {} ({level:?})",
                        a.feature
                    ),
                ));
            }
        }
        let mut used = BTreeSet::new();
        let mut missing = BTreeSet::new();
        for d in &mut analysis.dispositions {
            let mut reasons = BTreeSet::new();
            let mut decisions = Vec::new();
            for f in &d.features {
                let level = self.level(f)?;
                let ack = accepted.get(f);
                let decision = match (level, ack) {
                    (CapabilityLevel::Exact, _) => Decision::Exported,
                    (CapabilityLevel::Baked, _) => Decision::Baked,
                    (CapabilityLevel::PreviewOnly, _) => Decision::PreviewOnly,
                    (_, None) => {
                        missing.insert(format!(
                            "{}:{f}:{}:<reason>",
                            self.target.as_str(),
                            level.action().unwrap()
                        ));
                        Decision::Blocked
                    }
                    (CapabilityLevel::Approximate, _) => Decision::Approximated,
                    (CapabilityLevel::Unsupported, _) => Decision::Omitted,
                };
                if matches!(decision, Decision::Omitted | Decision::Approximated) {
                    analysis.warnings.push(
                        json!({"code":"degraded","feature":f,"decision":decision,
                        "logical":d.track.logical,"file":d.track.file,"pointer":d.track.pointer,
                        "reason":ack.map(|a| &a.reason)}),
                    );
                }
                used.insert(f.clone());
                if let Some(a) = ack {
                    reasons.insert(a.reason.clone());
                }
                analysis.occurrences.push(Occurrence {
                    track: d.track.clone(),
                    feature: f.clone(),
                    level,
                    decision: decision.clone(),
                    reason: ack.map(|a| a.reason.clone()),
                });
                decisions.push(decision);
            }
            // Individual omitted features stay in occurrences. A layer with a
            // baked pose and omitted cues is still present in the playback.
            d.decision = [
                Decision::Blocked,
                Decision::Approximated,
                Decision::Baked,
                Decision::Exported,
                Decision::Omitted,
                Decision::PreviewOnly,
            ]
            .into_iter()
            .find(|d| decisions.contains(d))
            .unwrap();
            d.reason =
                (!reasons.is_empty()).then(|| reasons.into_iter().collect::<Vec<_>>().join(" / "));
        }
        for key in accepted.keys().filter(|k| !used.contains(*k)) {
            analysis
                .warnings
                .push(json!({"code":"degrade_unused","feature":key}));
        }
        analysis.accept_template = missing.into_iter().collect();
        Ok(accepted)
    }
}
