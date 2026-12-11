import argparse
import hashlib
import json
import os
import pathlib
import random
import re
import subprocess

from report import package


ROOT = pathlib.Path(__file__).resolve().parents[2]
HERE = pathlib.Path(__file__).resolve().parent


def load_lines(path):
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]



def verify_asset(directory, asset):
    path = directory / (asset['sha256'] + '.gguf')
    if path.stat().st_size != asset['bytes']:
        raise ValueError(f'Wrong asset size: {path}')
    with path.open('rb') as source:
        digest = hashlib.file_digest(source, 'sha256').hexdigest()
    if digest != asset['sha256']:
        raise ValueError(f'Wrong asset digest: {path}')
    return path


def export_inputs(corpus, output):
    copied = output / 'cases.json'
    copied.write_text(json.dumps(corpus, indent=2))
    env = dict(os.environ, REAL_MEMBER_BENCHMARK=str(copied))
    with (output / 'export.log').open('w') as log:
        subprocess.run(['cargo', 'test', '-p', 'centraid-assist', 'audit_and_export_real_member_benchmark', '--', '--nocapture'], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
    inputs = load_lines(output / 'real_member_benchmark.inputs.jsonl')
    ids = [case['id'] for case in corpus['cases']]
    if len(ids) != len(set(ids)) or ids != [row['id'] for row in inputs]:
        raise ValueError('Exported input IDs must match every unique corpus case in order')
    return inputs


def route_request(exported):
    boundary = exported['prompt'].index('<|im_end|>\n') + len('<|im_end|>\n')
    return dict(static_prefix=exported['prompt'][:boundary], dynamic_prompt=exported['prompt'][boundary:], gbnf_grammar=exported['grammar'], lora_on=True, max_tokens=144, stop=['<|im_end|>'])


def answer_requests(cases, control=False):
    source = (ROOT / 'crates/assist/src/turn.rs').read_text()
    match = re.search(r'const PREFIX: &str = "(.*?)";', source, re.S)
    if match is None:
        raise ValueError('Cannot locate the current answer prefix; update the diagnostic extractor')
    prefix = (HERE / 'control-prefix.txt').read_text() if control else json.loads('"' + match.group(1) + '"')
    suffix = '<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n'
    rows = []
    for case in cases:
        if case['category'] not in ('conversation', 'followup_conversation', 'answer_common'):
            continue
        recent = case.get('state', {}).get('recent_turns', [])[-2:]
        if control:
            prompt = ''.join('<|im_start|>user\n' + turn['user'][:120] + '<|im_end|>\n<|im_start|>assistant\n' + turn['assistant'][:120] + '<|im_end|>\n' for turn in recent)
            prompt += '<|im_start|>user\n' + case['user_text'] + suffix
        else:
            state = 'SESSION_STATE:\n'
            if recent:
                state += 'RECENT:\n' + ''.join('U: ' + turn['user'][:120] + '\nA: ' + turn['assistant'][:120] + '\n' for turn in recent)
            prompt = '<|im_start|>user\n' + state + case['user_text'] + suffix
        rows.append(dict(case=case, forced_chat_diagnostic=True, prompt_control=control, request=dict(static_prefix=prefix, dynamic_prompt=prompt, lora_on=False, max_tokens=256, stop=['<|im_end|>'])))
    return rows


def infer(rows, output, args, assets):
    command = [str(args.binary), '--model', str(assets[0]), '--adapter', str(assets[1]), '--threads', str(args.threads)]
    env = dict(os.environ, ASSIST_STEP_GPU_LAYERS='0', ASSIST_STEP_ALTERNATES='1')
    with output.with_suffix('.stderr.log').open('w') as err, output.open('w') as dest:
        proc = subprocess.Popen(command, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err, text=True, env=env)
        try:
            ready = json.loads(proc.stdout.readline())
            if ready.get('ready') is not True:
                raise ValueError(f'Engine did not become ready: {ready}')
            for index, source in enumerate(rows):
                row = dict(source)
                proc.stdin.write(json.dumps(row['request']) + '\n')
                proc.stdin.flush()
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError(f'Engine exited during case {row["case"]["id"]}')
                row['reply'] = json.loads(line)
                dest.write(json.dumps(row, ensure_ascii=False) + '\n')
                dest.flush()
                if (index + 1) % 50 == 0:
                    print(f'{output.name}: {index + 1}/{len(rows)}', flush=True)
            proc.stdin.close()
            if proc.wait() != 0:
                raise RuntimeError(f'Engine exited with status {proc.returncode}')
            return ready
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait()


def audit(path, output):
    with output.open('w') as dest, output.with_suffix('.stderr.log').open('w') as err:
        subprocess.run(['cargo', 'run', '-q', '-p', 'centraid-assist', '--example', 'audit_text_routes', '--', str(path)], cwd=ROOT, stdout=dest, stderr=err, check=True)


def compare(original, repeated):
    first = {row['case']['id']: row for row in original}
    second = {row['case']['id']: row for row in repeated}
    if len(first) != len(original) or len(second) != len(repeated) or first.keys() != second.keys():
        raise ValueError('Repeat must contain the same unique case IDs')
    selected = [key for key in first if first[key]['runtime_selection']['selected_ir'] != second[key]['runtime_selection']['selected_ir']]
    primary = [key for key in first if first[key]['reply'].get('text') != second[key]['reply'].get('text')]
    return dict(cases=len(first), selected_ir_differences=selected, primary_text_differences=primary)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--assets-dir', required=True, type=pathlib.Path)
    parser.add_argument('--out', required=True, type=pathlib.Path)
    parser.add_argument('--binary', type=pathlib.Path, default=ROOT / 'target/debug/assist-step')
    parser.add_argument('--cases', type=pathlib.Path, default=HERE / 'cases.json')
    parser.add_argument('--phase', choices=['routing', 'chat', 'all'], default='all')
    parser.add_argument('--threads', type=int, default=4)
    args = parser.parse_args()
    if args.threads <= 0:
        parser.error('--threads must be positive')
    args.assets_dir = args.assets_dir.resolve(strict=True)
    args.binary = args.binary.resolve(strict=True)
    args.out = args.out.resolve()
    bundle = json.loads((ROOT / 'crates/assist/model.json').read_text())['current']
    assets = [verify_asset(args.assets_dir, bundle['base']), verify_asset(args.assets_dir, bundle['adapter']['asset'])]
    corpus = json.loads(args.cases.read_text())
    args.out.mkdir(parents=True, exist_ok=False)
    context = {key: corpus[key] for key in ('now_iso', 'tz')}
    metadata = dict(bundle=bundle, evaluation_context=context, phase=args.phase, threads=args.threads, gpu_layers=0, model_changed=False, git_head=subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(), cases_sha256=hashlib.sha256(args.cases.read_bytes()).hexdigest())
    metadata['working_tree_dirty'] = bool(subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT, text=True).strip())
    (args.out / 'manifest.json').write_text(json.dumps(metadata, indent=2))
    if args.phase in ('routing', 'all'):
        inputs = export_inputs(corpus, args.out)
        rows = [dict(case=case, request=route_request(exported), evaluation_context=context) for case, exported in zip(corpus['cases'], inputs, strict=True)]
        metadata['engine'] = infer(rows, args.out / 'candidates.jsonl', args, assets)
        audit(args.out / 'candidates.jsonl', args.out / 'audited-routes.jsonl')
        random.Random(20261211).shuffle(rows)
        infer(rows, args.out / 'repeated-candidates.jsonl', args, assets)
        audit(args.out / 'repeated-candidates.jsonl', args.out / 'repeated-audited-routes.jsonl')
        first = load_lines(args.out / 'audited-routes.jsonl')
        summary = compare(first, load_lines(args.out / 'repeated-audited-routes.jsonl'))
        summary['shuffle_seed'] = 20261211
        summary['cases_without_selected_ir'] = [row['case']['id'] for row in first if row['runtime_selection']['selected_ir'] is None]
        summary['structural_reference_mismatches'] = [row['case']['id'] for row in first if row['runtime_selection']['selected_ir'] != row['runtime_selection']['expected_ir']]
        (args.out / 'repeat-summary.json').write_text(json.dumps(summary, indent=2))
    if args.phase in ('chat', 'all'):
        for control, name in [(False, 'chat-answers.jsonl'), (True, 'chat-controls.jsonl')]:
            rows = answer_requests(corpus['cases'], control)
            for row in rows:
                row['evaluation_context'] = context
            metadata['engine'] = infer(rows, args.out / name, args, assets)
    (args.out / 'manifest.json').write_text(json.dumps(metadata, indent=2))
    archive = package(args.out)
    print(f'Open {args.out / "report.html"}. Full evidence: {archive}. Structural mismatches require semantic review.')


if __name__ == '__main__':
    main()
