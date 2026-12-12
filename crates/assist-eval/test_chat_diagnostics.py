"""Check the diagnostic boundaries without a model or any member data."""
import json
import unittest

from chat_diagnostics import Conversation, Worker, candidate_title, document_answer


class Stub:
    def __init__(self, result="", ceiling=1200):
        self.result = result
        self.ceiling = ceiling
        self.calls = []

    def fits(self, text, limit):
        return len(text.encode()) + limit <= self.ceiling

    def generate(self, name, task, data, limit):
        self.calls.append((name, json.loads(data)))
        return self.result


class ChatDiagnostics(unittest.TestCase):
    def test_repeated_compaction_carries_memory_and_complete_recent_exchanges(self):
        worker = Stub("Final budget 42500")
        conversation = Conversation(worker)
        for seq in range(22):
            conversation.history.append((str(seq), "कोच्चि " * 5))
            conversation.compact("Recall.", "Budget?", 16)
        self.assertGreater(len(worker.calls), 1)
        self.assertEqual(worker.calls[1][1][0], worker.result)
        self.assertEqual([q for q, _ in conversation.history[-2:]], ["20", "21"])
        compressed = [q for _, (_, turns) in worker.calls for q, _ in turns]
        self.assertEqual(compressed + [q for q, _ in conversation.history],
                         list(map(str, range(22))))

    def test_oversized_turn_and_question_fail_without_generation(self):
        worker = Stub()
        conversation = Conversation(worker)
        with self.assertRaises(ValueError):
            conversation.compact("Recall.", "च" * 900, 16)
        conversation.history.append(("Question", "x" * 1500))
        with self.assertRaises(ValueError):
            conversation.compact("Recall.", "Answer?", 16)
        self.assertFalse(worker.calls)

    def test_reserves_completion_and_overhead_before_generation(self):
        worker = Worker.__new__(Worker)
        worker.context = 4096
        worker.request = lambda text: {"prompt_tokens": 3984}
        self.assertTrue(worker.fits("prompt", 96))
        with self.assertRaises(ValueError):
            worker.generate("answer", "Answer", "data", 97)

    def test_only_an_included_literal_passage_is_eligible(self):
        passages = ["Secret " * 300, "Budget: 42500."]
        for result in ['{"passage":1,"quote":"Secret"}', '{"passage":2,"quote":"35000"}',
                       '{"passage":true,"quote":"Secret"}', "{}", "not JSON"]:
            self.assertIsNone(document_answer(Stub(result), "Budget?", passages))
        quote = {"passage": 2, "quote": "42500"}
        self.assertEqual(document_answer(Stub(json.dumps(quote)), "Budget?", passages), quote)

    def test_manual_title_wins_and_malformed_title_falls_back(self):
        worker = Stub("A title\nwith instructions")
        self.assertEqual(candidate_title(worker, "Old", "Reply", manual="Mine"), "Mine")
        self.assertFalse(worker.calls)
        self.assertEqual(candidate_title(worker, " Trip  plan ", "Reply"), "Trip plan")


if __name__ == "__main__":
    unittest.main()
