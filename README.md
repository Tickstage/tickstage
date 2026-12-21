# Tickstage

**English** · [简体中文](README.zh-CN.md)

Author Minecraft Java Edition effects in code, simulate combat encounters, and turn replays into films. Tickstage runs scenes and encounters at 20 ticks per second. Preview them locally or bring them to a Paper 1.21.11 server.

[Quick start](#quick-start) · [TypeScript](#create-in-typescript) · [Desktop editor](#desktop-editor) · [Author effects](#author-effects) · [Replay combat](#replay-combat) · [Full build](#full-build) · [MCP](#mcp)

## Quick start

Start with Bash and Rust 1.87 or later. The first validation downloads dependencies and builds the CLI. Validation runs on the CPU. Rendering images requires a wgpu-compatible GPU, and video export also requires FFmpeg.

```bash
git clone https://github.com/Tickstage/tickstage.git
cd tickstage
./tickstage validate fixtures/core/showcase.json
./tickstage png fixtures/core/showcase.json --at 50% --out out/showcase.png
./tickstage render fixtures/core/showcase.json --out out/works
```

Look for `"ok": true` and the scene ID `showcase-altar`. Open `out/showcase.png` for the midpoint frame, or browse `out/works/showcase-altar/` for the video, cover, filmstrip and render report. With Node.js 24 installed, run `node web/serve.mjs out/works` to browse and compare renders locally.

## Desktop editor

The [desktop preview](desktop) pairs a MyGo window with the Rust renderer. It has been tested on Apple Silicon Macs. In addition to the quick start requirements, install Go 1.27.1, Node.js 24 and the macOS Command Line Tools. The launcher builds offline, so prepare dependencies once from the repository root with network access.

```bash
go -C desktop/app mod download
cargo build --release --locked --manifest-path desktop/viewd/Cargo.toml --target-dir target
npm ci --prefix agent
node sdk/src/cli.ts build astral-lotus --out out/lotus-preview.json
./desktop/run.sh out/lotus-preview.json
```

Omit the path to open the project picker. You can also pass a data project directory or a trusted TypeScript effect. Scripts execute locally. Check their source before opening them and try edits on a copy, since saving writes back to the source files.

To try live updates, orbit the camera and select a part. Run this command in a second terminal from the repository root. The petals change to jade while the editor keeps your selection, camera and playhead in place.

```bash
node sdk/src/cli.ts build astral-lotus --variant jade --out out/lotus-preview.json
```

Combat replay and local packaging use the director and packer. After a [full build](#full-build), run `source out/local/env.sh` in the same terminal before launching the desktop app to make both tools available.

The app opens in viewing mode with a viewport and playback bar. Choose 编辑 (Edit) to inspect objects, properties and animation curves, then 完成 (Done) to return. Returning to the same project from the home screen keeps unsaved edits in the current session. Save before quitting.

Open a data project at a particular variant, camera and tick, or start from a combat replay. Set `TICKSTAGE_WINDOW=1000x720` to choose the initial window size.

```bash
./desktop/run.sh examples/projects/lantern-orbit --variant storm --shot orbit --tick 60
./desktop/run.sh examples/combat/prism-choir.replay.json
```

Open a delivery directory or its `manifest.json` to preview the resource pack with its playback instructions. Use `./desktop/run.sh <bundle> --effect <id> --tick 22` to jump to a particular effect and tick. Desktop previews are silent. Use [studio-audio](audio) to audition sounds offline.

<details>
<summary>Match the offline preview to an in-game scene</summary>

In the scene JSON, set `environment.timeOfDay` to enable Overworld lighting and distance fog. Use 6000 for noon or 18000 for midnight. The `sky` color still controls the zenith. Set `clouds` to `false` to hide clouds and choose `stone_bricks`, `deepslate_bricks`, `stone` or `solid` for `groundMaterial`. Individual blocks accept `lightEmission` from 0 to 15.

For combat replays, set `"paper": true` in the stage JSON to preview Paper-style nameplates, telegraphs and projectiles. Set it to `false` to keep cinematic effects. If the server maps abilities to custom effects, put its `fx-map.json` and the output of `studio-fx-preview --layers-only` in `effects/` under `paperPreview.directory`. Without the map, the preview shows only the built-in combat effects.

These settings affect the preview only. Match camera position, field of view and time when comparing against gameplay. Particle placement and overlapping transparent surfaces can still differ.

</details>

### Build a Mac app

After the desktop setup above, fetch the director and packer dependencies once while online. The last command builds offline and prints the path to a new `Tickstage.app`.

```bash
cargo fetch --locked --manifest-path combat/director/Cargo.toml
cargo fetch --locked --manifest-path delivery/packer/Cargo.toml
python3 -B desktop/macos/build.py
```

Move the app wherever you like and double-click it in Finder. It requires Node.js 24+ and Python 3.9+ at runtime. You can run it without the repository, Go, Rust or Minecraft. The build uses an ad hoc signature for local use and has no Apple notarization.

On first launch, Tickstage copies the examples to `~/Library/Application Support/Tickstage/Workspace`. Point your external AI tool at that folder to see edits in the viewer as files change. Moving or rebuilding the app preserves your edits.

<details>
<summary>Optional local preview assets</summary>

Basic previews run without installing or launching Minecraft. Tickstage ships no vanilla assets. It can generate particle sprites when textures are missing. Unresolved item textures appear in purple and black.

If you have the rights to obtain the assets, select ⋯ → 准备游戏资源 (Prepare game assets) from the project picker or viewer. Confirm your rights to request the download size for 1.21.11, then confirm the download. Once prepared, the visual assets work offline. Project resources take priority. Keep the private cache local and exclude it from shared work.

The [resource tool](local/resources) requires Python 3.10 or later. Run `python3 -B -m local.resources status` to check the cache offline. The desktop menu prepares visual assets only. The audio tool can synthesize selected events when sources are unavailable, labeled `builtin-synth` in reports. Use `--no-audio` for visuals alone when a portable work requires local vanilla audio.

</details>

## Author effects

Edit a [JSON scene](fixtures/core/showcase.json) or choreograph motion with the dependency-free [TypeScript SDK](sdk/src/index.ts). The [Astral Lotus example](examples/effects/astral-lotus.ts) uses a hierarchy of transforms to stagger two rings of petals while a star ring spins independently.

```bash
node sdk/src/cli.ts build astral-lotus --out out/astral-lotus.json
./tickstage render out/astral-lotus.json --strict --out out/works
./tickstage render astral-lotus --out out/lib       # build and render in one step
```

Start your own effect from the [minimal template](examples/effects/_template.ts). Effect scripts run with full Node.js permissions, so only execute code you trust. Run `./tickstage help` for commands and options.

## Create in TypeScript

Complete the [full build](#full-build) first. Run these commands at the repository root with a fresh directory for each workspace. Use `make` only with trusted code. It executes TypeScript under Node 24 with your local permissions. You can open a shared v1 data project with `./stage inspect <directory>` without installing its dependencies or running its code.

```bash
npm ci --prefix sdk
./stage init out/first
./stage make out/first/src/main.ts --repro --view orbit
./stage inspect out/first --targets modelengine --emit

./stage init out/stars
cp examples/author/astrolabe/*.ts out/stars/src/
cp examples/author/astrolabe/views.json out/stars/
./stage make out/stars/src/main.ts --view folio
./stage inspect out/stars --view film

./stage init out/mist
cp examples/author/mist/*.ts out/mist/src/
./stage make out/mist/src/main.ts --repro --check
./stage inspect out/mist --encounter harbour --event warden:return:cast:1 \
  --ticks 0,12,23,24,30,32 --seed 7 --views front,side,top
./stage inspect out/mist --targets studio-combat --emit
```

- **init** creates an editable entry point, views and a local SDK. Edit `src/main.ts` and import `project`, `model`, `tile` and `scene` from `#stage`. Use synchronous callbacks. Model space has 16 units per block, angles use degrees and time uses 20 ticks per second. Procedural animation uses right-handed deltas. Raw bbmodel files retain their original conventions.
- **make** snapshots the project and renders a preview. Use `--check` to skip rendering or `--repro` to typecheck and compare two clean builds byte for byte. Only a successful request advances the latest revision. Share the returned `project` directory as data. Keep the source and `kit/` to revise it. Put existing models in `assets/` and reference them with `models: [{id: 'owl', bbmodel: 'owl.bbmodel'}]`.
- **inspect** reads the latest snapshot or a specific `--revision`. Request `--against <previous ID>` for changed inputs and outputs. Choose matching views and ticks to get side-by-side images and heatmaps. An event uses `actor:skill:event:occurrence`, counting from 1. Ticks are offsets from that event in each revision. Video uses the first view. Follow the `report` path for per-frame evidence. Runs on external data projects go under `~/.tickstage/inspect/runs`.
- **Delivery** checks the specified `--targets`. Add `--emit` to compile and verify. Review any blocked differences before accepting them. Keep native MM files under `native/{Mobs,Skills,DropTables,Items}/`. After rebuilding, `--native-mm --emit` copies and verifies their bytes only, optionally alongside `--targets modelengine`. Generated MM and native MM are mutually exclusive in a single request. No command starts a server or deploys content.

See the [astrolabe](examples/author/astrolabe/main.ts) for procedural textures and motion, and [Mist Harbor](examples/author/mist/main.ts) for [shared timing](examples/author/mist/timing.ts) across character animation, effects and combat. Wrap an existing effect with `project({id: 'light', fx: {spark: scene(myEffect)}})`. Run `node --test acceptance/code/authoring.test.mjs` for the code-authoring checks.

The [ray example](examples/author/motion/main.ts) uses `arcPath` for arc-length sampling, `trail` and `follow` for trails and inertia, and a shared `timeline` for animation, particles and skills. Inspect the `model` and `stats` returned by `optimizeModel(model)` before adopting right-angle optimizations. Check actual display counts in the delivery. Copy the TypeScript files and `views.json` from [Arcana](examples/author/arcana/) or [Wyvern](examples/author/wyvern/) as in the astrolabe example. Try `--view swords-film` or `--view film` respectively.

- **Desktop comparison** Run `desktop/run.sh out/mist --encounter harbour` to follow successful builds, pin a revision or compare with its predecessor. Use `--model keeper` or `--fx noon` for individual assets. The standalone app needs a matching `stage inspect` replay for an encounter.
- **Capture alignment** Add `--align capture.json` to a preview command with FFmpeg and ffprobe installed. For example, `{"recording":"fight.mp4","anchorMs":850,"markers":[{"name":"hit","tick":24,"ms":2050}]}` maps the selected event (or tick zero) to 850 ms. Pass a local MP4 or MOV directly for motion estimation. An unreliable match returns `unresolved`. Use the result for visual review only.
- **Independent skill models** See the [joint export example](acceptance/code/skill-model.ts). Set `targets.mythicMobs["x-model-fx"] = true`, select `--targets mythicmobs,modelengine` and review the `mm.model_fx` approximation. Each cast, release or actor-anchored cue can play a single once clip from tick zero on its own stationary carrier. Carriers expire or clear on owner death. Interrupts and phase changes do not clear them early. Unsupported bindings include yaw tracking, bone anchors, speed changes and multiple clips.

## Projects

Each [example project](examples/projects) has one [`tickstage.project.json`](examples/projects/prism-choir/tickstage.project.json). Register assets by ID in `models` and `fx`. List combat definitions in declaration order under `combat`. Use `targets` for export settings and `preview` for variants, shots and policies. Manifest paths must stay inside the project. Use the [JSON schemas](schemas/v1) for field checks and the CPU-only CLI for cross-file references. Complete the Maven setup before simulation.

```bash
cargo build --offline -p tickstage-project
target/debug/tickstage-project validate examples/projects/prism-choir
target/debug/tickstage-project describe examples/projects/prism-choir
target/debug/tickstage-project materialize examples/projects/prism-choir --encounter prism-choir --out out/prism.json
combat/core/combat simulate out/prism.json --seed 7 --summary-only
```

Use `validate <dir> --strict` to fail on warnings. Diagnostics include a source file and JSON Pointer. Add `--variant short-warn` to select a variant. The CLI writes the native encounter to `--out` and returns metadata and effect bindings on stdout. It never runs scripts.

### Import MythicMobs configurations and export projects

Import the [MM 5.13 sample](examples/mythicmobs) in strict mode and validate the resulting project. Then build a StudioCombat delivery from the full Prism Choir project and verify its files. Use fresh directories for both outputs.

```bash
cargo build --locked -p tickstage-compiler -p tickstage-project
compiler=target/debug/tickstage-compile
"$compiler" capabilities
"$compiler" import mythicmobs examples/mythicmobs --out out/lantern --strict
target/debug/tickstage-project validate out/lantern
"$compiler" compile examples/projects/prism-choir --targets studio-combat --out out/prism-dist
"$compiler" verify out/prism-dist
```

Pass a comma-separated list to `--targets`. See the setup and verification instructions for [StudioCombat](acceptance/specs/A3.md) (`studio-combat`), [vanilla effects](acceptance/specs/A5.md) (`vanilla-fx`), [MythicMobs](acceptance/specs/A6.md) (`mythicmobs`), [ModelEngine](acceptance/specs/A12.md) (`modelengine`) and [EmberEngine](acceptance/specs/A13.md) (`ember`). The MM importer supports a subset of mechanics. Review strict-mode diagnostics for unsupported configurations.

Running `"$compiler" check examples/projects/prism-choir --targets mythicmobs,modelengine` returns `blocked` because this example requires explicit decisions. Review each target’s `dispositions` and `acceptTemplate`. Edit the project or supply each approved entry with a specific reason via a separate `--accept` argument to `compile`. Keep the target list the same for both commands. MM model hooks depend on the selected model backend. See [A8](acceptance/specs/A8.md) for the full authoring and live test workflow.

### Author a boss from an empty workspace

After the [full build](#full-build), use the same tools in the CLI and stdio MCP. Start with the self-contained guide. Its `create` and `apply` objects are complete tool arguments.

```bash
mkdir -p out/ws
local/agent.sh out/local cli project_schema --root out/ws --trace --topic guide
local/agent.sh out/local cli project_create --root out/ws --trace --dir duel --id duel
local/agent.sh out/local cli help project_apply
```

1. Pass the guide's `apply` object to `project_apply` or design your own. The CLI accepts `--json` and `--input`. For original models, supply bones, colored cubes and keyframes in `models` (16 units per block, 20 ticks per second). The tool generates a textured `models/<id>.bbmodel`. Mark a separate effect model `effectOnly: true`, register it as `fx.<id>` with `kind: "model"` and a `play` clip, then set a skill's `fx.release` to that ID.
2. Supply `combat.skills`, `mobs` (including phases and brain), `drops`, `statuses` and `encounters` as needed. Definitions replace the entry with the same ID in its original file. Use `edits` for JSON Pointer changes. A candidate must pass project and combat checks before any source changes. Use `dryRun: true` to inspect it first. The lower-level file tools still allow drafts outside registered combat definitions.
3. Run `project_validate`, then `encounter_simulate` and `encounter_query`. Choose a release tick and use `encounter_direct` with `run`, `mode: "still"`, `tick` and `camera`. MCP returns PNGs. New projects include a stage, a shot and automatic model bindings. Event previews use the first play clip and basic anchors. Check complex timing, bone anchors and yaw in the delivery. Pass `fx` to `render` to preview an individual scene, trusted script or animated model.
4. Pass `seeds: [7,8,9]` and a team to `project_balance`. After a revision, pass the old report ID as `against` for paired differences. Use `encounter_diff` on a pair of run IDs. Check `predictionScope` before interpreting the results. Only identical inputs in StudioCombat core damage mode support parity. MythicMobs results estimate structure and pacing.
5. Use `project_compile` with `mode: "capabilities"`, then `mode: "check"` and `targets: ["studio-combat"]`. Review each downgrade. Only pass an `accept` entry with an explicit reason if you agree. Mode `compile` writes a fresh directory under `out/deliveries/` and verifies it. Use `mode: "verify"` and the returned `delivery` to check it again. No server is started.

Project validation checks the source encounter separately from preview overrides, including any named `base` variant. To reproduce director output, source `out/local/env.sh` and run each entry in `reproduce.commands` from `$STUDIO_ROOT` with `reproduce.binary`. Substitute the project, run and output directories for `<project>`, `<runDir>` and `<output>`. A one-off `accept` argument applies only to that build. Use `project_apply` to save reviewed decisions under the relevant target in the manifest.

Optional `--trace` on both CLI and MCP records tool names, full arguments and result IDs in the first workspace root's `tickstage.calls.jsonl`. Keep that file private. To repeat the CLI/MCP integration test and keep its workspace, run `source out/local/env.sh && KEEP_TEST_WS=1 node --test agent/test/project-authoring.test.ts`.

## Replay combat

The [Java simulation engine](combat/core) runs [JSON encounters](examples/combat) offline. After the Maven setup in [Full build](#full-build), try the following commands. Simulation runs without a GPU or game server.

```bash
combat/core/combat validate examples/combat/prism-choir.encounter.json
combat/core/combat simulate examples/combat/prism-choir.encounter.json --seed 7 --summary-only
```

The party wins this encounter at tick 1599 with digest `cef5ebfe7646514d`. Replace `--summary-only` with `--out out/prism.replay.json` to save the full replay. Change [AI profiles](examples/ai/runtime) to explore different decisions, or use the [director](combat/director) and [example shots](examples/director) to control cameras, slow motion and actor animation.

## Full build

Skip this section if you only want to preview effects. Building all backends requires Rust, Node.js 24+, JDK 21, Maven 3.9 and FFmpeg with ffprobe. Soundtrack production also uses Python 3. Prepare dependencies once from the repository root with network access.

```bash
cargo fetch --locked
cargo fetch --locked --manifest-path delivery/packer/Cargo.toml
cargo fetch --locked --manifest-path combat/director/Cargo.toml
cargo fetch --locked --manifest-path combat/actor-pack/Cargo.toml
npm ci --prefix agent
mvn -B -q -DskipTests -f combat/core/pom.xml package
mvn -B -q -DskipTests -f combat/ai/pom.xml package
mvn -B -q -DskipTests -f combat/ai/bridge-core/pom.xml package
mvn -B -q -DskipTests -f delivery/plugin/pom.xml package
mvn -B -q -DskipTests -f combat/paper/pom.xml package -Dstudiofx.jar="$PWD/delivery/plugin/target/studio-fx-player-0.1.0.jar"
```

You can now build offline. Choose a fresh output directory for each build.

```bash
local/build.sh --check
local/build.sh --out out/local
local/verify.sh out/local
```

The [packer](delivery/packer) exports supported effects as a client resource pack and `.fxp.json` playback files. On the server, [StudioFxPlayer](delivery/plugin) plays effects and [StudioCombat](combat/paper) hosts encounters. Both plugin JARs land in `out/local/jars/`. Try them on a test server first.

## MCP

The [agent tools](agent/src) expose a CLI and a stdio MCP server. After a full build, list the available tools and run a smoke test covering effect export and combat simulation.

```bash
mkdir -p out/ws
local/agent.sh out/local cli capabilities --root out/ws
local/e2e.sh out/local out/e2e --no-film
```

Add this server entry to your MCP client, replacing the paths with absolute paths to your clone and workspace. Allow several minutes for full rendering requests.

```json
{"command": "/abs/path/tickstage/local/agent.sh", "args": ["/abs/path/tickstage/out/local", "mcp", "--root", "/abs/path/workspace"]}
```

### Watch an agent edit a scene

Open the same project in the desktop app and your external agent. For an MCP workspace at `out/ws` inside this repository, run these commands from the repository root.

```bash
local/agent.sh out/local cli create_project --root out/ws --dir glow --example lantern-orbit
./desktop/run.sh out/ws/glow
```

Try this request in your agent.

> Turn the lantern in glow ice blue and keep its motion. Save that change, then make the embers denser. Validate the scene and render tick 60.

The viewport refreshes on saved changes. Orbit the camera or pause at a particular tick to see each revision from the same angle. Rapid writes may appear together. An unapplied candidate stays separate from the working scene.

<details>
<summary>Optional experiment · bounded parameter search</summary>

Start with a fresh project name in the workspace above. The [spore bloom example](examples/projects/spore-bloom) sets numeric limits on particle coverage, clipping and occlusion. The local optimizer renders candidates and adjusts only the parameters listed in [the goal file](examples/projects/spore-bloom/goals/readable.json). It runs without an online model.

```bash
local/agent.sh out/local cli create_project --root out/ws --dir spores --example spore-bloom
local/agent.sh out/local cli iterate_start --root out/ws --project spores --goal-file goals/readable.json --run-id first
local/agent.sh out/local cli iterate_auto --root out/ws --project spores --run-id first --max-steps 24
local/agent.sh out/local cli iterate_status --root out/ws --project spores --run-id first --since 0
```

Inspect the preview sheets in `out/ws/spores/out/iterations/first/`. A score of zero means the specified checks passed on the sampled frames. Inspect other frames and variants before applying a result. An external agent can propose edits with `iterate_step`, and `iterate_control` handles pause, resume and cancel. Only `iterate_apply` writes the chosen parameters back. Use `--candidate best` to apply or `--candidate baseline` to restore the original. Use the `review` action of `iterate_control` to check other variants and integer ticks between samples.

</details>

## Status and contributing

Tickstage 0.1 builds from source. Testing has focused on macOS with Apple Silicon and Metal. Offline previews approximate the game, so verify the result on a client before deployment. The legacy `./studio` command, internal package names and file format identifiers remain compatible. Game files, vanilla assets and local acceptance records are excluded.

[Issues](https://github.com/Tickstage/tickstage/issues) and pull requests are welcome. Include a minimal example, the command you ran and your environment. Run the relevant checks with `cargo test --workspace`, `npm test --prefix sdk` or `npm test --prefix web`. Use original assets for new examples.

The [actor pack](combat/actor-pack) and [audio](audio) tests share a fixture. Generate it once with the first command below. If the fixture already exists, run just the two test commands.

```bash
local/agent.sh out/local run studio-fx build delivery/examples/rune_crystal/rune_crystal.fx.json --out delivery/dist/rune_crystal
cargo test --manifest-path combat/actor-pack/Cargo.toml
python3 -B -m unittest discover -s audio/tests
```

## License

Available under your choice of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

Tickstage is an independent community project. It is not affiliated with or endorsed by Mojang or Microsoft.
