"""Match MM debug execution against the actual generated metaskills."""
import json
import re


def mm_errors(text):
    # Paper sometimes prefixes just the exception header with a timestamp.
    messages = re.split(r'(?m)(?=^\[\d\d:\d\d:\d\d\] \[)', text)
    return [m.splitlines()[0] for m in messages
            if re.match(r'^\[[^]]+\] \[[^]]+/(?:WARN|ERROR|SEVERE)\]', m)
            and re.search(r'MythicMobs|\[Mythic\]|io\.lumine\.mythic|(?:Mobs|Skills|DropTables)/.+\.ya?ml', m, re.I)]


def read_skills(folder):
    # The emitter writes a single definition per file and JSON-quoted scalars.
    definitions = {}
    for path in folder.glob('*.yml'):
        body = path.read_text().split('\n  Skills:\n', 1)[1]
        lines = []
        for row in body.splitlines():
            if not row.startswith('    - '):
                break
            lines.append(json.loads(row[6:]))
        definitions[path.stem] = lines
    return definitions


LOG = re.compile(r'^\[\d\d:\d\d:\d\d\] \[([^]]+)/INFO\]: \[MythicMobs\] (.*)$')
RUN = re.compile(r'[|+\- ]*Running Skill (\S+) (?:Async|Sync) from MetaSkillMechanic')
MECHANIC = re.compile(r'Executing SkillMechanic \S+ with power .+? \(line: (.+)\)$')
EXECUTE = re.compile(r'(?:is an? \w+ skill\. Executing|Executing SkillMechanic as \w+ skill)')
CALL = re.compile(r'skill\{s=([^;}]+)')


def executed(text, definitions, casts, expected=None):
    """A cast counts only after following its own Run, any windup Release,
    and the logged dispatch of a matching concrete mechanic on that thread."""
    reachable, active, pending, done = {}, {}, {}, {}
    for index, line in enumerate(text.splitlines(), 1):
        event = LOG.match(line)
        if not event:
            continue
        thread, msg = event.groups()
        running = RUN.match(msg)
        if running:
            active.pop(thread, None)
            pending.pop(thread, None)
            name = running[1]
            if name in casts:
                trace = [name]
            elif name in reachable:
                trace = reachable[name] + [name]
            else:
                continue
            body = definitions[name]
            for action in body:
                child = CALL.match(action)
                if child and child[1] in definitions:
                    reachable[child[1]] = trace
            # Busy/GCD/cast effects before the release are not evidence.
            if len(trace) > 1 and not any(x.startswith('delay ') for x in body):
                active[thread] = trace
            continue
        if thread not in active:
            continue
        action = MECHANIC.search(msg)
        if action:
            pending.pop(thread, None)
            trace = active[thread]
            raw = action[1].replace('<&da>', '-')
            op = raw.split('{', 1)[0]
            if raw not in definitions[trace[-1]] or op in ('skill', 'variablesubtract'):
                continue
            if op in {'sound','particles','state'} and any(
                    a.split('{',1)[0] not in {'sound','particles','state'} for a in definitions[trace[-1]]):
                continue
            if expected and expected.get(trace[0]) != op:
                continue
            pending[thread] = dict(path=trace, mechanic=op, windowLine=index)
        elif thread in pending and EXECUTE.search(msg):
            proof = pending.pop(thread)
            done.setdefault(proof['path'][0], proof)
    return done
