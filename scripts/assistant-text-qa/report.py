import json
import pathlib
import zipfile


def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def package(directory):
    records = []
    for row in lines(directory / 'audited-routes.jsonl'):
        selection = row['runtime_selection']
        index = selection['index']
        candidate = row['reply'] if index == 0 else row['reply'].get('alternate', {})
        errors = [item for item in selection['candidates'] if item.get('parse_error') or item.get('ast_error') or item.get('provenance_error') or item.get('engine_error')]
        chosen_audit = next((item for item in selection['candidates'] if item['source_index'] == index), {})
        state = 'engine error' if selection.get('engine_error') else 'no parseable candidate' if index is None else 'guard refusal' if chosen_audit.get('ast_error') or chosen_audit.get('provenance_error') else 'structural match' if selection['selected_ir'] == selection['expected_ir'] else 'needs semantic review'
        records.append(dict(kind='routing', id=row['case']['id'], prompt=row['case']['user_text'], status=state, expected=row['case']['target_ir'], actual=candidate.get('text'), errors=errors, engine_error=selection.get('engine_error'), context=row['case'].get('state', {})))
    controls = {row['case']['id']: row for row in lines(directory / 'chat-controls.jsonl')}
    for row in lines(directory / 'chat-answers.jsonl'):
        records.append(dict(kind='answer pair', id=row['case']['id'], prompt=row['case']['user_text'], status='needs semantic review', actual=row['reply'], control=controls.get(row['case']['id'], {}).get('reply'), context=row['case'].get('state', {})))
    data = json.dumps(records, ensure_ascii=False).replace('<', '\\u003c')
    links = ' · '.join(f'<a href="{name}">{label}</a>' for name, label in [('manifest.json','Run configuration'), ('repeat-summary.json','Repeat comparison'), ('audited-routes.jsonl','Full route audit')] if (directory / name).exists())
    document = '''<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Assistant text diagnostics</title><style>body{font:16px system-ui;max-width:1100px;margin:32px auto;padding:0 18px;color:#19262b;background:#fafafa}input,select{padding:10px;margin:5px}article{padding:18px;background:white;border:1px solid #ccd6da;border-radius:10px;margin:14px 0}h2{font-size:18px}pre{white-space:pre-wrap;overflow-wrap:anywhere;background:#f1f4f5;padding:12px}small{color:#53666e}</style><h1>Assistant text diagnostics</h1><p>Synthetic diagnostics, not held-out accuracy. A structural mismatch requires semantic review. A selected IR can still fail a guard. These probes do not execute vault actions or commit writes.</p><label>Search <input id="query" placeholder="Case, request, output or error"></label><label>Status <select id="status"><option value="">All statuses</option></select></label><p id="count" aria-live="polite"></p><p>LINKS</p><main id="records"></main><script>const records=RECORDS;const q=document.getElementById('query'),s=document.getElementById('status'),list=document.getElementById('records');function el(tag,text,parent){const e=document.createElement(tag);e.textContent=text;parent.append(e);return e}for(const status of [...new Set(records.map(r=>r.status))]){const o=el('option',status,s);o.value=status}function render(){const rows=records.filter(r=>(!s.value||r.status===s.value)&&JSON.stringify(r).toLowerCase().includes(q.value.toLowerCase()));document.getElementById('count').textContent=rows.length+' of '+records.length+' records';list.replaceChildren();for(const r of rows){const a=el('article','',list);el('small',r.kind+' · '+r.id+' · '+r.status,a);el('h2',r.prompt,a);el('pre',JSON.stringify(r,null,2),a)}}q.addEventListener('input',render);s.addEventListener('input',render);render();</script></html>'''.replace('RECORDS', data).replace('LINKS', links)
    (directory / 'report.html').write_text(document)
    archive = pathlib.Path(str(directory) + '.zip')
    with zipfile.ZipFile(archive, 'x', zipfile.ZIP_DEFLATED) as output:
        for path in sorted(directory.iterdir()):
            if path.is_file() and path.suffix in ('.json', '.jsonl', '.log', '.html'):
                output.write(path, directory.name + '/' + path.name)
    return archive
