import hashlib
import json
import pathlib
import tempfile
import unittest
import zipfile

from report import package

import run


class EvidenceContractTest(unittest.TestCase):
    def test_corpus_and_paired_answer_ids_stay_unique(self):
        corpus = json.loads((run.HERE / 'cases.json').read_text())
        ids = [case['id'] for case in corpus['cases']]
        self.assertEqual(len(ids), 279)
        self.assertEqual(len(set(ids)), len(ids))
        current = run.answer_requests(corpus['cases'])
        control = run.answer_requests(corpus['cases'], control=True)
        self.assertEqual(len(current), 30)
        self.assertEqual([row['case']['id'] for row in current], [row['case']['id'] for row in control])
        self.assertTrue(all(not row['request']['lora_on'] for row in current + control))
        self.assertNotEqual(current[0]['request']['static_prefix'], control[0]['request']['static_prefix'])
        followup = next(row for row in current if row['case']['id'] == 'followup_conversation-01')
        self.assertIn('Buy a birthday card for Ada', followup['request']['dynamic_prompt'])

    def test_repeat_comparison_joins_by_id_and_rejects_missing_or_duplicate_rows(self):
        first = [dict(case={'id': name}, reply={'text': name}, runtime_selection={'selected_ir': {'Chat': {'source': None}}}) for name in ['a', 'b']]
        self.assertEqual(run.compare(first, first[::-1])['selected_ir_differences'], [])
        changed = json.loads(json.dumps(first))
        changed[0]['runtime_selection']['selected_ir'] = None
        changed[0]['reply']['text'] = 'wrong'
        self.assertEqual(run.compare(first, changed)['selected_ir_differences'], ['a'])
        self.assertEqual(run.compare(first, changed)['primary_text_differences'], ['a'])
        for bad in [first[:1], [first[0], first[0]]]:
            with self.assertRaises(ValueError):
                run.compare(first, bad)

    def test_asset_digest_is_checked_even_when_the_size_matches(self):
        with tempfile.TemporaryDirectory() as directory:
            content = b'synthetic asset'
            digest = hashlib.sha256(content).hexdigest()
            path = pathlib.Path(directory) / (digest + '.gguf')
            path.write_bytes(content)
            asset = dict(sha256=digest, bytes=len(content))
            self.assertEqual(run.verify_asset(path.parent, asset), path)
            path.write_bytes(b'x' * len(content))
            with self.assertRaises(ValueError):
                run.verify_asset(path.parent, asset)


    def test_report_escapes_embedded_text_and_excludes_weight_files(self):
        with tempfile.TemporaryDirectory() as parent:
            directory = pathlib.Path(parent) / 'evidence'
            directory.mkdir()
            row = dict(case={'id':'demo','user_text':'</script><script>bad()</script>'}, reply={'text':'Hello'})
            (directory / 'chat-answers.jsonl').write_text(json.dumps(row) + '\n')
            (directory / 'private.gguf').write_bytes(b'weights')
            archive = package(directory)
            document = (directory / 'report.html').read_text()
            self.assertNotIn('</script><script>bad()', document)
            self.assertIn('\\u003c/script>', document)
            with zipfile.ZipFile(archive) as result:
                self.assertNotIn('evidence/private.gguf', result.namelist())
                self.assertIn('evidence/report.html', result.namelist())
                self.assertIsNone(result.testzip())


if __name__ == '__main__':
    unittest.main()
