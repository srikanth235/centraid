"""Tests for checkpoint soup averaging and Stage-2 SimPO preference optimization."""
from __future__ import annotations

import json
import shutil
import tempfile
import unittest
from pathlib import Path

from adapter_train import config, preference

REV = "c" * 40


class PreferenceConfigTest(unittest.TestCase):
    def base_obj(self, **over: object) -> dict[str, object]:
        obj: dict[str, object] = {
            "name": "pref-v1",
            "base": {"model": "Qwen/Qwen3.5-0.8B", "revision": REV},
            "init_adapter": "/tmp/init",
            "pairs": "/tmp/pairs.jsonl",
            "outputs": "/tmp/out",
        }
        obj.update(over)
        return obj

    def test_defaults_and_validation(self) -> None:
        cfg = preference.parse_preference_config(self.base_obj())
        self.assertEqual(cfg.clarify_pair_weight, 1.5)
        self.assertEqual(cfg.sft_weight, 0.15)
        self.assertEqual(cfg.beta, 2.0)
        self.assertEqual(cfg.gamma, 0.5)
        for bad in (
            self.base_obj(extra=1),
            self.base_obj(beta=0.0),
            self.base_obj(gamma=-0.1),
            self.base_obj(clarify_pair_weight=0.0),
            self.base_obj(sft_weight=-0.5),
            self.base_obj(lr=True),
        ):
            with self.assertRaises(config.ConfigError):
                preference.parse_preference_config(bad)


class SoupAndSimpoTorchTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="soup-pref-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)

    def test_average_adapters_exact_weighted_mean_and_mismatch_refusal(self) -> None:
        import torch
        from adapter_train import soup
        from safetensors.torch import load_file, save_file

        cfg = {"r": 4, "lora_alpha": 8}
        d1, d2, d_bad, out = self.tmp / "a1", self.tmp / "a2", self.tmp / "bad", self.tmp / "out"
        for d, val, c in ((d1, 1.0, cfg), (d2, 5.0, cfg), (d_bad, 1.0, {"r": 8, "lora_alpha": 8})):
            d.mkdir()
            (d / "adapter_config.json").write_text(json.dumps(c), encoding="utf-8")
            save_file({"k": torch.full((2, 2), val, dtype=torch.float32)}, str(d / "adapter_model.safetensors"))

        soup.average_adapters([d1, d2], out, weights=[1.0, 3.0])
        merged = load_file(str(out / "adapter_model.safetensors"))
        self.assertTrue(torch.allclose(merged["k"], torch.full((2, 2), 4.0)))
        with self.assertRaisesRegex(config.ConfigError, "adapter_config.json"):
            soup.average_adapters([d1, d_bad], self.tmp / "out2")

    def test_simpo_pair_loss_and_run_preference_on_tiny_model(self) -> None:
        from adapter_train import trainer
        from test_trainer import tiny_model

        init_dir = self.tmp / "init_adapter"
        job = config.parse({
            "name": "init",
            "base": {"model": "tiny", "revision": REV},
            "lora": {"rank": 4, "alpha": 8},
            "data": {"train": str(self.tmp / "unused.jsonl")},
            "checkpoints": str(self.tmp / "ckpt"),
            "outputs": str(self.tmp / "init_out"),
        })
        peft_model, _ = trainer.wrap(tiny_model(seed=1), job)
        peft_model.save_pretrained(init_dir)

        pairs_path = self.tmp / "pairs.jsonl"
        rows = [
            {
                "prompt_ids": [2, 3, 4, 5, 6, 7, 8, 9],
                "chosen_ids": [10, 11],
                "rejected_ids": [12, 13, 14],
                "chosen_head": "CLARIFY",
            },
            {
                "prompt_ids": [2, 3, 4, 5, 6, 7, 8, 9],
                "chosen_ids": [15, 16],
                "rejected_ids": [17, 18],
                "chosen_head": "SELECT",
            },
        ]
        pairs_path.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")

        loss, acc = preference.simpo_pair_loss(
            peft_model,
            rows,
            "cpu",
            beta=2.0,
            gamma=0.5,
            clarify_pair_weight=1.5,
            sft_weight=0.15,
            min_prefix=4,
        )
        self.assertTrue(loss.requires_grad)
        self.assertGreaterEqual(acc, 0.0)
        self.assertLessEqual(acc, 1.0)

        out_dir = self.tmp / "pref_out"
        pcfg = preference.parse_preference_config({
            "name": "pref-tiny",
            "base": {"model": "tiny", "revision": REV},
            "init_adapter": str(init_dir),
            "pairs": str(pairs_path),
            "outputs": str(out_dir),
            "steps": 2,
            "bs": 2,
            "warmup": 1,
            "lr": 1e-4,
        })
        res = preference.run_preference(
            pcfg,
            self.tmp / "pref_work",
            base_loader=lambda _j, _d: tiny_model(seed=1),
            device="cpu",
            log=lambda *_: None,
        )
        self.assertEqual(res["steps_done"], 2)
        self.assertTrue((out_dir / "adapter" / "adapter_model.safetensors").is_file())
        self.assertTrue((out_dir / "run.json").is_file())


if __name__ == "__main__":
    unittest.main()
