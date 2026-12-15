use crate::*;

pub struct ModelEngine;
impl TargetBackend for ModelEngine {
    fn id(&self) -> TargetId {
        TargetId::ModelEngine
    }
    fn implemented(&self) -> bool {
        false
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        &[FeatureSpec {
            id: "me.not_implemented",
            target: TargetId::ModelEngine,
            level: CapabilityLevel::Unsupported,
            summary: "Backend not implemented",
        }]
    }
    fn analyze(&self, ctx: &CompileContext) -> TargetAnalysis {
        super::unavailable(self, ctx)
    }
    fn emit(
        &self,
        _: &CompileContext,
        _: &AcceptedSet,
        _: &mut ArtifactWriter,
    ) -> Result<TargetOutput> {
        Err(CompileError::new("not_implemented", self.id().as_str()))
    }
}
