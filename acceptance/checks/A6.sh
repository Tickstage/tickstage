#!/usr/bin/env bash
set -euo pipefail
cd "$ACCEPT_REPO"
exec python3 - <<'PY'
"""MM acceptance. All server/client operations go through the isolated bench."""
import json, os, re, shutil, signal, subprocess, sys, time
from pathlib import Path
from acceptance.checks.A6_evidence import executed, mm_errors, read_skills

repo = Path.cwd()
work = Path(os.environ['ACCEPT_WORK']).resolve()
result = Path(os.environ['ACCEPT_RESULT'])
bench = repo / 'acceptance/bench/bench.sh'
home = repo / 'out/acceptance/bench'
log = home / 'run/paper-12111/logs/latest.log'
account = os.getenv('TICKSTAGE_BENCH_ACCOUNT', 'TsBench')
steps, evidence = [], {}

def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)

def rel(file):
    return str(file.relative_to(repo))

def read(file):
    return json.loads(file.read_text())

def run(label, *args, code=0, doc=False):
    start = time.monotonic()
    path = work / f'{len(steps):02d}-{label}.log'
    p = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    path.write_bytes(p.stdout + p.stderr)
    steps.append(dict(name=label,status='pass' if p.returncode==code else 'fail',
                      seconds=round(time.monotonic()-start,2),log=rel(path)))
    require(p.returncode == code, f'{label} 退出码 {p.returncode}，见 {rel(path)}')
    return json.loads(p.stdout) if doc else p.stdout.decode()

def mct(label, *args):
    reply = run(label, bench, 'mct', *args, doc=True)
    require(reply.get('success') is True, f'mct {label} 失败')
    return reply['data']

def console(label, cmd):
    return mct(label, 'server','exec',cmd)

def offline():
    src = repo / 'examples/mythicmobs'
    imported = work / 'imported'
    bins = Path(os.getenv('CARGO_TARGET_DIR','target')).resolve() / 'debug'
    compiler = bins / 'tickstage-compile'
    project = bins / 'tickstage-project'
    run('build','cargo','build','--locked','--offline','-p','tickstage-project','-p','tickstage-compiler')
    summary = run('import',compiler,'import','mythicmobs',src,'--out',imported,'--strict',doc=True)
    require(summary['ok'] and summary == read(imported/'import-report.json')
            and summary['unsupported'] == [] and summary['skills'] >= 3,'导入报告不符合样例')
    evidence['import'] = rel(imported/'import-report.json')
    require(run('validate',project,'validate',imported,'--strict',doc=True)['ok'],'工程无效')
    bad = work/'unmapped'
    shutil.copytree(src,bad)
    raw = '    - ThirdPartySpell{level=7} @self'
    f = bad/'Skills/lantern.yml'
    f.write_text(f.read_text().rstrip()+'\n'+raw+'\n')
    reject = work/'rejected'
    strict = run('unsupported',compiler,'import','mythicmobs',bad,'--out',reject,'--strict',doc=True,code=1)
    require(not strict['ok'] and not (reject/'tickstage.project.json').exists() and
        any(r['raw']==raw and r['file']=='Skills/lantern.yml' and r['line']==len(f.read_text().splitlines())
            for r in read(reject/'import-report.json')['unsupported']),'未识别的机制未正确拒绝或定位')
    arena, replay = work/'arena.json',work/'replay.json'
    run('materialize',project,'materialize',imported,'--encounter','imported-arena','--out',arena)
    sim = run('simulate',repo/'combat/core/combat','simulate',arena,'--seed','7','--out',replay,doc=True)
    r = read(replay)
    require(sim['ok'] and sim['outcome']['winner']=='party' and r['summary']['digest']==sim['outcome']['digest'],'模拟无有效胜负或摘要不符')
    events = [e for e in r['events'] if e.get('actor')=='lanternkeeper']
    releases = {e['ability'] for e in events if e['type']=='release'}
    require({'beaconflash','nightchime','lanternbloom'} <= releases and
            any(e['type']=='hit' and e['tick']==5 and e.get('amount')==2 and e.get('ability')=='beaconflash'
                for e in events),'缺少 Boss 施法或延迟伤害')
    evidence.update(offlineReleases=sorted(releases),digest=r['summary']['digest'],replay=rel(replay))
    blocked = run('check',compiler,'check',imported,'--targets','mythicmobs',doc=True,code=1)
    require(blocked['code']=='capability_blocked','未确认差异时导出未被阻止')
    custom = os.environ.get('ACCEPT_PROJECT')
    flags = [] if custom else [
        '--accept','mythicmobs:mm.damage_vanilla_formula:approximate:实机以原版减伤为准',
        '--accept','mythicmobs:mm.range_3d:approximate:平坦场地采用三维距离',
        '--accept','mythicmobs:mm.selector:approximate:场上仅一名玩家']
    out = work/'dist'
    compiled = run('compile',compiler,'compile',custom or imported,'--targets','mythicmobs','--out',out,*flags,doc=True)
    dest = out/compiled['projectId']/'mythicmobs'
    require(compiled['ok'] and run('verify',compiler,'verify',dest,doc=True)['ok'],'导出包校验失败')
    report = read(dest/'compile-report.json')
    require(report['predictionScope']['a4ParityGuaranteed'] is False and
            len(report['inventory']) == len(report['dispositions']) > 0,'缺少预测边界或轨道记录')
    evidence['compile'] = rel(dest/'compile-report.json')
    install = work/'plugins'/'MythicMobs'
    for kind in ['Skills','Mobs','DropTables']:
        if (dest/kind).is_dir():
            shutil.copytree(dest/kind,install/kind)
    candidates = report['output']['mobs']
    boss = next((candidates[k] for k in report['plan']['exportMobs'] if candidates[k]['role']=='boss'),None)
    require(boss and len(boss['casts'])>=2, '需要能施放两个不同技能的 Boss')
    require(custom or boss['name']=='TS_lanternkeeper','导出的 Boss 不符')
    return boss, install.parent

def verify_log():
    text = log.read_text()
    ver = re.search(r'\[MythicMobs\].*?MythicMobs(?: Premium)? v(5\.13\.\d+(?:\.\d+)*) .*successfully loaded',text)
    require(ver and 'running Paper version 1.21.11-' in text,'服务器没有成功加载 Paper 1.21.11 和 MM 5.13.x')
    require('MythicMobs configuration file loaded successfully' in text,'缺少配置成功加载记录')
    errors = mm_errors(text)
    require(not errors,'MM 加载或运行异常，见 server.log\n'+'\n'.join(errors[:4]))
    evidence['mythicMobs'] = ver.group(1)

def check_photo(name):
    file = work/name
    mct('screenshot','screenshot','--output',str(file))
    require(file.is_file() and file.stat().st_size > 8192 and file.read_bytes()[:8]==b'\x89PNG\r\n\x1a\n','无有效实机截图')
    evidence.setdefault('screenshots',[]).append(rel(file))

def live(boss):
    verify_log()
    name, entity = boss['name'],boss['type'].lower()
    assets = work/'plugins/MythicMobs'
    definitions = read_skills(assets/'Skills')
    configured = float(re.search(r'(?m)^  Health: (.+)$',(assets/'Mobs'/f'{name}.yml').read_text())[1])
    require(re.fullmatch('[a-z0-9_]+',entity) and re.fullmatch('[A-Za-z0-9_-]+',name),'非法 Boss 标识')
    mct('info','info')
    if mct('player','status','health')['data']['isDead']:
        mct('respawn','client','respawn')
        mct('ready','client','wait-ready')
    for tag,cmd in [
        ('light','time set noon'),('weather','weather clear'),
        ('natural-spawns','gamerule minecraft:spawn_mobs false'),
        ('clear-effects',f'effect clear {account}'),
        ('buffer',f'effect give {account} minecraft:health_boost 120 4 true'),
        ('health',f'effect give {account} minecraft:instant_health 1 9 true'),
        ('survival',f'gamemode survival {account}'),('view',f'tp {account} 0.0 -60.0 -3.5 0 7'),
        ('difficulty','difficulty normal')]:
        console(tag,cmd)
    if os.getenv('ACCEPT_PROJECT'):
        # A supplied encounter may be balanced for a whole party. Keep the
        # observer alive for the second release, without enabling creative mode.
        console('observer',f'effect give {account} minecraft:resistance 90 4 true')
    else:
        console('regeneration','gamerule minecraft:natural_health_regeneration false')
    before = mct('before','status','health')['data']['health']
    console('debug','mm debug 4')
    offset = log.stat().st_size
    console('spawn',f'mm mobs spawn {name} 1 world,0,-60,0')
    target = f'@e[type=minecraft:{entity},x=0,y=-60,z=0,distance=..7,sort=nearest,limit=1]'
    query = console('query',f'data get entity {target} Health')
    hp = re.search(r'has the following entity data: ([\d.]+)f', '\n'.join(query['output']))
    require(hp and float(hp[1]) > 0, '未在场地查询到存活的 Boss')
    attr = console('attribute',f'attribute {target} minecraft:max_health get')
    maximum = re.search(r'(?im)value of attribute .+? is ([\d.]+)', '\n'.join(attr['output']))
    require(maximum and float(maximum[1])>0, '未读到 Bukkit 生命属性上限')
    evidence['bossHealth'] = dict(yamlHealth=configured, bukkitHealth=float(hp[1]),
        bukkitMaxHealth=float(maximum[1]), mythicVirtualHealth=None, healthParityVerified=False)
    # Wake threat-table / neutral mobs using the player as the damage source.
    console('engage',f'damage {target} 1 minecraft:player_attack by {account}')
    deadline = time.monotonic()+30
    skills = set(boss['casts'].values())
    expected = {} if os.getenv('ACCEPT_PROJECT') else {
        boss['casts']['beaconflash']:'damage', boss['casts']['nightchime']:'damage',
        boss['casts']['lanternbloom']:'heal'}
    with log.open('rb') as stream:
        stream.seek(offset)
        window = ''
        while True:
            window += stream.read().decode(errors='replace')
            proof = executed(window,definitions,skills,expected)
            cast = set(proof)
            if len(cast)>=2 and expected.keys()<=cast:
                break
            require(time.monotonic()<deadline, f'施法证据不足，实测 {sorted(cast)}')
            time.sleep(.15)
    require(f'Spawned 1x {name}!' in window,'未找到指定 MM Boss 的生成确认')
    # Negative controls use this run's own log, including the real health and
    # spawn receipts. Outer starts, or a windup without Release, must not pass.
    starts = '\n'.join(l for l in window.splitlines() if '_Cast_' in l and 'Running Skill' in l)
    require(not executed(starts,definitions,skills,expected), '仅外层施法被计为执行')
    no_release = '\n'.join(l for l in window.splitlines() if not ('Running Skill' in l and '_Release_' in l))
    unconfirmed = executed(no_release,definitions,skills,expected)
    require(all(k not in unconfirmed for k,v in proof.items() if any('_Release_' in n for n in v['path'])),
            '前摇未结束已计为执行')
    evidence.update(boss=name,casts=sorted(cast),mechanics=proof)
    def capture(name):
        if os.getenv('ACCEPT_PROJECT'):
            # A moving boss may already be behind the original viewpoint.
            actor = target.replace('distance=..7','distance=..48')
            console('frame', f'execute at {actor} run tp {account} ~ ~ ~-9 0 2')
        check_photo(name)
    capture('boss.png')
    after = mct('after','status','health')['data']
    if not os.getenv('ACCEPT_PROJECT'):
        require(0 < after['health'] < before, '客户端没有记录到存活状态下的真实掉血')
    evidence['playerHealth'] = [before,after['health']]
    mct('events','events','tail','12')
    capture('cast.png')
    console('quiet','mm debug 0')
    verify_log()

def interrupted(*_):
    raise RuntimeError('测试中断')

for sig in (signal.SIGINT,signal.SIGTERM,signal.SIGHUP):
    signal.signal(sig,interrupted)
failure = None
started = False
try:
    require(mm_errors('[00:00:01] [Server thread/ERROR]: test\n\tat io.lumine.mythic.synthetic.Test.run(Test.java:1)'),
            '未识别跨行 MM 异常')
    boss, plugins = offline()
    jars = [Path(os.environ['TICKSTAGE_MM_JAR'])] if os.getenv('TICKSTAGE_MM_JAR') else list(
        (repo/'acceptance/.cache/plugins').glob('*[Mm]ythic[Mm]obs*.jar'))
    require(len(jars)==1 and jars[0].is_file(),'请用 TICKSTAGE_MM_JAR 指定一个本机 MM 5.13.x jar')
    # Keep the plugin from installing its optional sample dialogs. They
    # reference missing example quests even on a stock empty installation.
    dialogs = plugins/'MythicMobs/dialogs'
    dialogs.mkdir()
    (dialogs/'ExampleDialogs.yml').write_text('# No example dialogs in this test\n')
    # A failed up handles its own teardown. Never stop a pre-existing bench.
    run('up',bench,'up','--plugin',jars[0].resolve(),'--plugin',plugins)
    started = True
    live(boss)
except Exception as exc:
    failure = str(exc)
    if started:
        try:
            mct('failure-events','events','tail','12')
            check_photo('failure.png')
        except Exception:
            pass
finally:
    if started:
        try:
            # Remove only this check's summoned type in the isolated arena.
            console('cleanup-boss', f"minecraft:kill @e[type=minecraft:{boss['type'].lower()},x=0,y=-60,z=0,distance=..48]")
            console('cleanup-effects', f'effect clear {account}')
            console('cleanup-health', f'effect give {account} minecraft:instant_health 1 9 true')
            console('cleanup-regeneration', 'gamerule minecraft:natural_health_regeneration true')
            console('cleanup-spawns', 'gamerule minecraft:spawn_mobs true')
            console('cleanup-difficulty', 'difficulty peaceful')
            if not failure:
                verify_log()
        except Exception as exc:
            failure = failure or str(exc)
        try:
            run('down',bench,'down')
        except Exception as exc:
            failure = f'{failure or ""} 清理失败 {exc}'
        if log.is_file():
            shutil.copyfile(log,work/'server.log')
            evidence['serverLog'] = rel(work/'server.log')
    doc = dict(status='fail' if failure else 'pass',reason=failure or '严格导入、离线模拟、导出、加载、召唤和多技能施放通过',
               steps=steps,evidence=evidence)
    result.write_text(json.dumps(doc,ensure_ascii=False,indent=2)+'\n')
    print(doc['reason'])
sys.exit(int(failure is not None))
PY
