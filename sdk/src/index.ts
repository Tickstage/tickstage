export * from './types.ts';
export * from './math.ts';
export { Rng, deriveSeed, hashString } from './rng.ts';
export { param } from './params.ts';
export type { ParamSchema, ParamSpec, ParamValues, ParamInput } from './params.ts';
export { SceneBuilder, Phase, DisplayTrack, EMITTER_DEFAULTS } from './builder.ts';
export type { EmitOptions, AnimateOptions, EmitterProps, Val, PhaseInfo, DisplayOptions, PathOptions } from './builder.ts';
export { displayPoseAt, sampleKeys, applyEase, eulerToMatrix, matrixToEuler, composeEuler, unwrapEuler, mulMat3, rotateVec } from './display.ts';
export type { Mat3, ResolvedPose } from './display.ts';
export { defineEffect, buildEffect, formatScene, sha256, describeEffect, variantNames, SDK_VERSION } from './effect.ts';
export type { Effect, EffectDef, BuildOptions, BuildResult, SceneManifest } from './effect.ts';
export { validateScene, computeStats, collapseIssues, collisionDensity, checkInputSize, LIMITS } from './validate.ts';
export type { ValidationResult, SceneStats } from './validate.ts';
export { loadEffect, resolveEffectPath, listEffectFiles, EXAMPLES_DIR, STUDIO_ROOT } from './loader.ts';
export {
  Rig,
  RigNode,
  RigError,
  quatFromAxisAngle,
  quatFromEuler,
  quatMul,
  quatNormalize,
  quatToMatrix,
  matrixToQuat,
  quatSlerp,
  rotationAngleDeg,
  axisAngleMatrix,
  matrixToEulerNear,
  progress,
  stagger,
  spinDeg,
  curve,
} from './rig.ts';
export type { Quat, LocalPose, Inherit, NodeOptions, PartOptions, WorldPose, RigOptions, RigReport, RigPartReport, RigErrorStat } from './rig.ts';
export { DELIVERY_LIMITS, TARGETS, checkPaper, parseTargets } from './delivery.ts';
export type { Target, DeliveryCheck } from './delivery.ts';

export { project, scene } from './author/project.ts';
export type { ProjectModel, ProjectOptions } from './author/project.ts';
export { tile, buildAtlas } from './author/atlas.ts';
export type { Tile, Face, Paint, Side, AtlasBox, Atlas, AtlasFace, AtlasOptions } from './author/atlas.ts';
export { model } from './author/model.ts';
export type { ModelAsset, ModelOptions, ModelWriter } from './author/model.ts';
export type { ClipWriter } from './author/model-animation.ts';

export { arcPath, type PathPose } from './motion/path.ts';
export { follow, trail, type FollowOptions } from './motion/follow.ts';
export { timeline } from './motion/timeline.ts';
export { optimizeModel, type OptimizationStats } from './author/optimize.ts';
export { defineProps, defineTimeline, defineRules, defineQuest, defineMinigame } from './author/rules.ts';
