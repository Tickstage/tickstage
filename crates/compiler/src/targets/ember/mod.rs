use crate::*;

pub struct Ember;
impl TargetBackend for Ember {
    fn id(&self) -> TargetId {
        TargetId::Ember
    }
    fn implemented(&self) -> bool {
        false
    }
    fn capabilities(&self) -> &'static [FeatureSpec] {
        &[FeatureSpec {
            id: "ember.not_implemented",
            target: TargetId::Ember,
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
