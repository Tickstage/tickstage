# Tickstage

**English** · [简体中文](README.zh-CN.md)

Author Minecraft Java Edition effects in code, simulate combat encounters, and turn replays into films. Tickstage runs scenes and encounters at 20 ticks per second. Preview them locally or bring them to a Paper 1.21.11 server.

[Quick start](#quick-start) · [Author effects](#author-effects) · [Replay combat](#replay-combat) · [Full build](#full-build) · [MCP](#mcp)

## Quick start

Start with Bash and Rust 1.87 or later. The first validation downloads dependencies and builds the CLI. Validation runs on the CPU. Rendering images requires a wgpu-compatible GPU, and video export also requires FFmpeg.

```bash
git clone https://github.com/kzheart/tickstage.git
cd tickstage
./tickstage validate fixtures/core/showcase.json
./tickstage png fixtures/core/showcase.json --at 50% --out out/showcase.png
./tickstage render fixtures/core/showcase.json --out out/works
```

Look for `"ok": true` and the scene ID `showcase-altar`. Open `out/showcase.png` for the midpoint frame, or browse `out/works/showcase-altar/` for the video, cover, filmstrip and render report. With Node.js 24 installed, run `node web/serve.mjs out/works` to browse and compare renders locally.

## Author effects

Edit a [JSON scene](fixtures/core/showcase.json) or choreograph motion with the dependency-free [TypeScript SDK](sdk/src/index.ts). The [Astral Lotus example](examples/effects/astral-lotus.ts) uses a hierarchy of transforms to stagger two rings of petals while a star ring spins independently.

```bash
node sdk/src/cli.ts build astral-lotus --out out/astral-lotus.json
./tickstage render out/astral-lotus.json --strict --out out/works
./tickstage render astral-lotus --out out/lib       # build and render in one step
```

Start your own effect from the [minimal template](examples/effects/_template.ts). Effect scripts run with full Node.js permissions, so only execute code you trust. Run `./tickstage help` for commands and options.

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

## Status and contributing

Tickstage 0.1 builds from source. Testing has focused on macOS with Apple Silicon and Metal. Offline previews approximate the game, so verify the result on a client before deployment. The legacy `./studio` command, internal package names and file format identifiers remain compatible. Game files, vanilla assets and local acceptance records are excluded.

[Issues](https://github.com/kzheart/tickstage/issues) and pull requests are welcome. Include a minimal example, the command you ran and your environment. Run the relevant checks with `cargo test --workspace`, `npm test --prefix sdk` or `npm test --prefix web`. Use original assets for new examples.

## License

Available under your choice of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).

Tickstage is an independent community project. It is not affiliated with or endorsed by Mojang or Microsoft.
