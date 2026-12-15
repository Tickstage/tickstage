use crate::*;

pub struct VanillaFx;
impl TargetBackend for VanillaFx {
    fn id(&self) -> TargetId {
        TargetId::VanillaFx
    }
    fn implemented(&self) -> bool {
        false
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        &[FeatureSpec {
            id: "vanilla.not_implemented",
            target: TargetId::VanillaFx,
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
