"""The trainer on a tiny random Qwen3.5 on the CPU: what it freezes, where the adapters land, what it writes, and that a resume is exact."""
import hashlib
import json
import random
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import torch
from transformers import Qwen3_5ForCausalLM, Qwen3_5TextConfig

from adapter_train import checkpoints, config, datagen, hf, trainer, vision
import test_hf

VOCAB, LAYERS = 48, 4  # layers 0-2 are linear attention, layer 3 full attention (every fourth)


def tiny_model(seed: int = 0, *, dtype: torch.dtype = torch.float32) -> Qwen3_5ForCausalLM:
    torch.manual_seed(seed)
    cfg = Qwen3_5TextConfig(vocab_size=VOCAB, hidden_size=32, intermediate_size=64, num_hidden_layers=LAYERS, num_attention_heads=4,
                            num_key_value_heads=2, head_dim=8, linear_num_value_heads=4, linear_num_key_heads=2,
                            linear_key_head_dim=8, linear_value_head_dim=8, tie_word_embeddings=True, initializer_range=0.5)
    return Qwen3_5ForCausalLM(cfg).to(dtype=dtype)


def records(n, seed=0):
    rng = random.Random(seed)
    out = []
    for i in range(n):
        ids = [rng.randrange(2, VOCAB) for _ in range(rng.randrange(12, 24))]
        weights = [0.0] * 6 + [1.0 if rng.random() < 0.7 else 3.0 for _ in range(len(ids) - 6)]
        out.append({"id": "r%d" % i, "render": {"input_ids": ids, "weights": weights, "text": ""}})
    return out


def write_jsonl(path, recs):
    with open(path, "w", encoding="utf-8") as fh:
        for r in recs:
            fh.write(json.dumps(r) + "\n")


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="trainer-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        write_jsonl(self.tmp / "train.jsonl", records(10))
        write_jsonl(self.tmp / "val.jsonl", records(4, seed=9))

    def job(self, name="t", **train):
        t = {"seed": 3, "lr": 5e-3, "bs": 2, "steps": 6, "warmup": 1, "max_len": 64, "checkpoint_every": 2}
        t.update(train)
        return config.parse({
            "name": name, "base": {"model": "tiny", "revision": "b" * 40}, "lora": {"rank": 4, "alpha": 8},
            "data": {"train": str(self.tmp / "train.jsonl"), "val": str(self.tmp / "val.jsonl")},
            "checkpoints": str(self.tmp / ("ckpt-" + name)), "outputs": str(self.tmp / ("out-" + name)), "train": t})

    def go(self, job, work, **kw):
        return trainer.run(job, self.tmp / work, base_loader=lambda j, d: tiny_model(), device="cpu", log=lambda *_: None, **kw)

    def adapter_weights(self, job):
        from safetensors.torch import load_file

        return load_file(str(Path(job.outputs) / "adapter" / "adapter_model.safetensors"))


class StepsTest(unittest.TestCase):
    def test_which_records_a_step_reads_is_a_pure_function_of_the_seed(self):
        a = [trainer.batch_for_step(7, 3, 5, s) for s in range(10)]
        b = [trainer.batch_for_step(7, 3, 5, s) for s in range(10)]
        self.assertEqual(a, b)
        self.assertNotEqual(a, [trainer.batch_for_step(7, 3, 6, s) for s in range(10)])

    def test_each_record_is_read_once_per_epoch(self):
        n, bs = 6, 2
        epoch = [i for s in range(3) for i in trainer.batch_for_step(n, bs, 1, s)]
        self.assertEqual(sorted(epoch), list(range(n)))
        two = [i for s in range(6) for i in trainer.batch_for_step(n, bs, 1, s)]
        self.assertEqual(sorted(two[n:]), list(range(n)))
        self.assertNotEqual(two[:n], two[n:])  # a reshuffle

    def test_a_batch_that_crosses_an_epoch_takes_the_rest_of_one_and_the_start_of_the_next(self):
        got = trainer.batch_for_step(5, 3, 2, 1)  # records 3..5: two of epoch 0, one of epoch 1
        self.assertEqual(len(got), 3)
        e0 = trainer.batch_for_step(5, 5, 2, 0)
        self.assertEqual(got[:2], e0[3:5])

    def test_the_learning_rate_warms_up_and_decays_to_configured_floor(self):
        j = config.parse({"name": "n", "base": {"model": "m", "revision": "a" * 40}, "data": {"train": "x"}, "checkpoints": "c", "outputs": "o",
                          "train": {"lr": 1.0, "warmup": 4, "steps": 14}})
        self.assertAlmostEqual(trainer.lr_at(j, 0), 0.25)
        self.assertAlmostEqual(trainer.lr_at(j, 3), 1.0)
        self.assertAlmostEqual(trainer.lr_at(j, 14), 0.02)
        self.assertTrue(all(trainer.lr_at(j, s) >= trainer.lr_at(j, s + 1) for s in range(4, 14)))
        j_custom = config.parse({"name": "n", "base": {"model": "m", "revision": "a" * 40}, "data": {"train": "x"}, "checkpoints": "c", "outputs": "o",
                                 "train": {"lr": 1.0, "warmup": 4, "steps": 14, "lr_min_ratio": 0.1}})
        self.assertAlmostEqual(trainer.lr_at(j_custom, 14), 0.1)


class VisionLossTest(unittest.TestCase):
    def test_image_patches_reach_the_model_and_do_not_receive_label_weight(self):
        import base64
        import io
        from types import SimpleNamespace
        from PIL import Image
        import torch
        from adapter_train import trainer

        buf = io.BytesIO()
        Image.new("RGB", (16, 16), "red").save(buf, format="PNG")
        record = {"input_ids": [1, 4, 2, 3], "labels": [-100, -100, -100, 3],
                  "weights": [0., 0., 0., 3.], "image_png": base64.b64encode(buf.getvalue()).decode()}

        class Pixels:
            merge_size = 2
            def __call__(self, images, return_tensors):
                self.color = images[0].getpixel((0, 0))
                return {"image_grid_thw": torch.tensor([[1, 4, 4]]), "pixel_values": torch.ones((16, 3))}

        class RecordingModel:
            def __call__(self, **inputs):
                self.inputs = inputs
                return SimpleNamespace(logits=torch.ones((1, len(inputs["logits_to_keep"]), 8),
                                                         requires_grad=True))

        model = RecordingModel()
        pixels = Pixels()
        processor = SimpleNamespace(image_processor=pixels, tokenizer=SimpleNamespace(convert_tokens_to_ids=lambda _: 4))
        row = {"render": {"input_ids": record["input_ids"], "weights": record["weights"]}, "image_png": record["image_png"]}
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "train.jsonl"
            write_jsonl(path, [row])
            def length(rec):
                return vision.expanded_length(rec, processor)
            dropped, stats = datagen.load(path, max_len=4, image_length=length)
            self.assertFalse(dropped)
            self.assertEqual(stats["dropped_too_long"], 1)
            kept, stats = datagen.load(path, max_len=7, image_length=length)
            self.assertEqual(stats["tokens"], 7)
            with self.assertRaisesRegex(ValueError, "exceeds max_len"):
                trainer.record_loss(model, {**record, "max_len": 4}, "cpu", processor)
        loss, count, _ = trainer.record_loss(model, kept[0], "cpu", processor)
        self.assertEqual(pixels.color, (255, 0, 0))
        self.assertEqual(model.inputs["input_ids"].tolist(), [[1, 4, 4, 4, 4, 2, 3]])
        self.assertEqual(model.inputs["logits_to_keep"].tolist(), [5])
        self.assertEqual(count, 1)
        loss.backward()


class RunTest(Base):
    def test_only_the_adapters_train_and_they_sit_on_the_language_model_targets(self):
        peft_model, adapted = trainer.wrap(tiny_model(), self.job())
        trainable = [n for n, p in peft_model.named_parameters() if p.requires_grad]
        self.assertTrue(trainable and all("lora_" in n for n in trainable))
        for n, p in peft_model.named_parameters():
            if "embed_tokens" in n or "norm" in n or "lm_head" in n:
                self.assertFalse(p.requires_grad, n)
        kinds = {n.rsplit(".", 1)[1] for n in adapted}
        self.assertEqual(kinds, {"in_proj_qkv", "in_proj_z", "out_proj", "q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"})
        self.assertFalse(any("in_proj_a" in n or "in_proj_b" in n for n in adapted))
        # 3 linear blocks x 3 + 1 full block x 4 + FFN 3 x 4 blocks
        self.assertEqual(len(adapted), 3 * 3 + 4 + 3 * 4)

    def test_a_target_that_matches_nothing_is_an_error_not_a_silent_no_op(self):
        j = config.parse({**self.job().raw, "lora": {"rank": 4, "targets": ["in_proj_a"]}})
        model = tiny_model()
        # in_proj_a exists in the linear blocks; a model without them proves the guard
        for layer in model.model.layers:
            if hasattr(layer, "linear_attn"):
                del layer.linear_attn.in_proj_a
        with self.assertRaisesRegex(config.ConfigError, "no module"):
            trainer.wrap(model, j)

    def test_a_run_trains_writes_the_adapter_and_the_record_and_leaves_the_base_alone(self):
        job = self.job()
        before = {k: v.clone() for k, v in tiny_model().state_dict().items()}
        res = self.go(job, "w1")
        self.assertTrue(res["done"])
        self.assertEqual(res["step"], 6)
        out = Path(job.outputs)
        self.assertTrue((out / "adapter" / "adapter_model.safetensors").is_file())
        self.assertTrue((out / "adapter" / "adapter_config.json").is_file())
        rec = json.loads((out / "run.json").read_text(encoding="utf-8"))
        self.assertEqual(rec["steps_done"], 6)
        self.assertEqual(rec["base"]["revision"], "b" * 40)
        self.assertEqual(rec["data"]["train"]["sha256"], hashlib.sha256((self.tmp / "train.jsonl").read_bytes()).hexdigest())
        self.assertIsNone(rec["resumed_from_step"])
        self.assertIn("val_loss", rec["metrics"])
        self.assertEqual(set(rec["adapter_files"]), {"adapter/adapter_model.safetensors", "adapter/adapter_config.json"} | set(rec["adapter_files"]))
        # the tensors are the ones the converter reads: PEFT names, lora_A / lora_B, on the targets only, no embeddings
        names = list(self.adapter_weights(job))
        self.assertTrue(names and all(".lora_A." in n or ".lora_B." in n for n in names))
        self.assertFalse(any("embed" in n or "lm_head" in n or "norm" in n for n in names))
        self.assertTrue(all(n.startswith("base_model.model.model.layers.") for n in names), names[:2])
        # the base weights the run loaded are what a fresh load gives: nothing outside the adapters moved
        self.assertTrue(all(torch.equal(before[k], v) for k, v in tiny_model().state_dict().items()))

    def test_training_moves_the_loss(self):
        recs = records(4, seed=1)
        write_jsonl(self.tmp / "train.jsonl", recs)
        write_jsonl(self.tmp / "val.jsonl", recs)  # the same records: the held-out loss is then the training loss
        j0 = self.job("a", steps=1, lr=1e-9)
        j1 = self.job("b", steps=30, lr=2e-2, checkpoint_every=30, bs=4)
        before = self.go(j0, "w0")["metrics"]["val_loss"]
        after = self.go(j1, "w1")["metrics"]["val_loss"]
        self.assertLess(after, before - 0.05)

    def test_a_resumed_run_ends_with_exactly_the_weights_of_a_straight_run(self):
        straight = self.job("straight")
        self.assertTrue(self.go(straight, "ws")["done"])
        halted = self.job("halted")
        calls = []

        def stop():
            calls.append(1)
            return len(calls) == 3  # a SIGTERM during step 3

        first = self.go(halted, "w-a", stop=stop)
        self.assertEqual((first["done"], first["step"]), (False, 3))
        self.assertEqual(checkpoints.newest(halted.checkpoints), (3, "ckpt-00000003"))  # written at the stop, not at the mark
        second = self.go(halted, "w-b")  # a new machine: a new scratch directory
        self.assertTrue(second["done"])
        self.assertEqual(json.loads((Path(halted.outputs) / "run.json").read_text(encoding="utf-8"))["resumed_from_step"], 3)
        a, b = self.adapter_weights(straight), self.adapter_weights(halted)
        self.assertEqual(sorted(a), sorted(b))
        for k in a:
            self.assertTrue(torch.equal(a[k], b[k]), k)

    def test_changed_input_at_the_same_location_stops_resume_before_loading_the_model(self):
        gguf = self.tmp / "base.gguf"
        gguf.write_bytes(b"synthetic base")
        raw = self.job("changed", steps=2).raw
        job = config.parse({**raw, "base": {**raw["base"], "gguf": str(gguf), "weights": "q4_0_dequantised"}})
        self.go(job, "first", stop=lambda: True)
        for source in (self.tmp / "train.jsonl", self.tmp / "val.jsonl", gguf):
            with self.subTest(source=source):
                original = source.read_bytes()
                source.write_bytes(original + b"changed")
                loader = mock.Mock()
                with self.assertRaisesRegex(config.ConfigError, "input digests"):
                    trainer.run(job, self.tmp / "second", base_loader=loader, device="cpu")
                loader.assert_not_called()
                source.write_bytes(original)
        self.go(job, "last")
        rec = json.loads((Path(job.outputs) / "run.json").read_text(encoding="utf-8"))
        self.assertEqual(rec["base"]["gguf_sha256"], hashlib.sha256(gguf.read_bytes()).hexdigest())

    def test_requested_validation_interval_and_final_evaluation(self):
        for every, expected in ((0, 1), (1, 4), (2, 2), (3, 2)):
            job = self.job(f"val-{every}", steps=4, eval_every=every)
            with self.subTest(every=every), mock.patch.object(trainer, "evaluate", wraps=trainer.evaluate) as evaluate:
                self.go(job, f"val-{every}")
                self.assertEqual(evaluate.call_count, expected)

    def test_a_checkpoint_of_another_job_is_refused(self):
        job = self.job("x")
        self.go(job, "w-a", stop=lambda: True)  # halts after step 1 with a checkpoint
        other = config.parse({**job.raw, "train": {**job.raw["train"], "lr": 1e-3}})
        with self.assertRaisesRegex(config.ConfigError, "different job file"):
            self.go(other, "w-b")

    def test_data_that_is_not_the_pinned_file_stops_the_run_before_the_model_loads(self):
        job = config.parse({**self.job().raw, "data": {**self.job().raw["data"], "train_sha256": "0" * 64}})
        loaded = []
        with self.assertRaisesRegex(config.ConfigError, "pins"):
            trainer.run(job, self.tmp / "w", base_loader=lambda j, d: loaded.append(1), device="cpu", log=lambda *_: None)
        self.assertEqual(loaded, [])

    def test_a_data_version_from_the_dataset_repo_trains_and_is_named_in_the_record(self):
        import zstandard

        repo = self.tmp / "repo"
        repo.mkdir(parents=True)
        for name in ("train", "val", "test"):
            raw = (self.tmp / ("val.jsonl" if name != "train" else "train.jsonl")).read_bytes()
            (repo / ("%s.jsonl.zst" % name)).write_bytes(zstandard.ZstdCompressor().compress(raw))
        manifest = test_hf.write_manifest(repo)
        asked = []
        inner = hf.local_fetch(repo)
        job = config.parse({**self.job().raw, "data": {"hf": "hf://datasets/srikanth235/centraid-assist-data@v0.2"},
                            "train": {**self.job().raw["train"], "steps": 2}})
        res = self.go(job, "wh", hf_fetch=lambda r, v, p, d: (asked.append(p), inner(r, v, p, d))[1])
        self.assertTrue(res["done"])
        self.assertNotIn("test.jsonl.zst", asked)
        rec = json.loads((Path(job.outputs) / "run.json").read_text(encoding="utf-8"))
        self.assertEqual(rec["data_source"]["revision"], "v0.2")
        self.assertEqual(rec["data_source"]["manifest"], manifest)
        self.assertEqual(rec["data"]["train"]["uri"], "hf://datasets/srikanth235/centraid-assist-data@v0.2#train.jsonl.zst")
        self.assertEqual(len(rec["data_source"]["manifest_sha256"]), 64)

    def test_a_zst_data_file_is_read_as_it_is(self):
        import zstandard

        raw = (self.tmp / "train.jsonl").read_bytes()
        (self.tmp / "train.jsonl.zst").write_bytes(zstandard.ZstdCompressor().compress(raw))
        job = config.parse({**self.job().raw, "data": {"train": str(self.tmp / "train.jsonl.zst")}, "train": {**self.job().raw["train"], "steps": 2}})
        self.assertTrue(self.go(job, "wz")["done"])

    def test_batched_text_loss_matches_sequential_record_loss(self):
        recs = [
            {"input_ids": [5, 6, 7, 8, 9, 10, 11, 12], "labels": [-100] * 5 + [10, 11, 12], "weights": [0.0] * 5 + [1.0, 3.0, 1.0]},
            {"input_ids": [5, 6, 7, 8, 9, 13, 14, 15, 16, 17, 18], "labels": [-100] * 7 + [15, 16, 17, 18], "weights": [0.0] * 7 + [1.0, 1.0, 3.0, 1.0]},
            {"input_ids": [5, 6, 7, 8, 9, 19, 20, 21, 22], "labels": [-100] * 6 + [20, 21, 22], "weights": [0.0] * 6 + [2.0, 1.0, 1.0]},
        ]
        mass = sum(sum(r["weights"][1:]) for r in recs)
        m1, _ = trainer.wrap(tiny_model(dtype=torch.float64), self.job())
        m1.train()
        m1.zero_grad()
        tot1 = cnt1 = hit1 = 0
        for rec in recs:
            loss, k, c = trainer.record_loss(m1, rec, "cpu")
            (loss / mass).backward()
            tot1 += float(loss.detach()) / mass
            cnt1 += k
            hit1 += c
        grads1 = {n: p.grad.clone() for n, p in m1.named_parameters() if p.grad is not None}

        m2, _ = trainer.wrap(tiny_model(dtype=torch.float64), self.job())
        m2.train()
        m2.zero_grad()
        loss2, cnt2, hit2 = trainer.batch_text_loss(m2, recs, "cpu")
        (loss2 / mass).backward()
        tot2 = float(loss2.detach()) / mass
        max_gdiff = max((p.grad - grads1[n]).abs().max().item() for n, p in m2.named_parameters() if p.grad is not None)
        self.assertEqual((cnt1, hit1), (cnt2, hit2))
        self.assertLess(abs(tot1 - tot2), 1e-5)
        self.assertLess(max_gdiff, 1e-5)

    def test_label_smoothing_applies_to_training_loss_and_leaves_eval_unsmoothed(self):
        recs = [
            {"input_ids": [5, 6, 7, 8, 9, 10, 11, 12], "labels": [-100] * 5 + [10, 11, 12], "weights": [0.0] * 5 + [1.0, 3.0, 1.0]},
            {"input_ids": [5, 6, 7, 8, 9, 13, 14, 15, 16, 17, 18], "labels": [-100] * 7 + [15, 16, 17, 18], "weights": [0.0] * 7 + [1.0, 1.0, 3.0, 1.0]},
            {"input_ids": [5, 6, 7, 8, 9, 19, 20, 21, 22], "labels": [-100] * 6 + [20, 21, 22], "weights": [0.0] * 6 + [2.0, 1.0, 1.0]},
        ]
        m, _ = trainer.wrap(tiny_model(), self.job())
        m.eval()
        with torch.no_grad():
            seq_tot = 0.0
            seq_cnt = seq_hit = 0
            for rec in recs:
                loss, k, c = trainer.record_loss(m, rec, "cpu", label_smoothing=0.1)
                seq_tot += float(loss.detach())
                seq_cnt += k
                seq_hit += c
            batched_ls, bat_cnt, bat_hit = trainer.batch_text_loss(m, recs, "cpu", label_smoothing=0.1)
            batched_raw, _, _ = trainer.batch_text_loss(m, recs, "cpu", label_smoothing=0.0)
        self.assertEqual((seq_cnt, seq_hit), (bat_cnt, bat_hit))
        self.assertLess(abs(seq_tot - float(batched_ls.detach())), 1e-5)
        self.assertGreater(abs(float(batched_ls.detach()) - float(batched_raw.detach())), 1e-5)

        job = self.job("ls", steps=2, label_smoothing=0.05)
        with mock.patch.object(trainer, "batch_text_loss", wraps=trainer.batch_text_loss) as spy:
            self.go(job, "w-ls")
        self.assertEqual(spy.call_count, 3)
        for call in spy.call_args_list[:2]:
            self.assertEqual(call.kwargs.get("label_smoothing"), 0.05)
        self.assertEqual(spy.call_args_list[2].kwargs.get("label_smoothing", 0.0), 0.0)

    def test_shared_prefix_fork_matches_full_sequence_loss_and_gradients(self):
        rng = random.Random(7)
        prefix = [rng.randrange(2, VOCAB) for _ in range(20)]
        recs = []
        for sl in (10, 14, 8, 12):
            suf = [rng.randrange(2, VOCAB) for _ in range(sl)]
            ids = prefix + suf
            weights = [0.0] * (len(prefix) + sl - 4) + [1.0, 3.0, 1.0, 2.0]
            labels = [t if w > 0.0 else datagen.IGNORE for t, w in zip(ids, weights)]
            recs.append({"input_ids": ids, "labels": labels, "weights": weights})
        mass = sum(sum(r["weights"][1:]) for r in recs)

        m, _ = trainer.wrap(tiny_model(seed=11), self.job(steps=2))
        self.assertTrue(all(p.dtype == torch.float32 for p in m.parameters() if p.is_floating_point()))
        with torch.no_grad():
            for n, p in m.named_parameters():
                if "lora_B" in n:
                    p.normal_(0, 0.1)
        m.train()

        m.zero_grad(set_to_none=True)
        l_ref, n_ref, h_ref = trainer._batch_text_loss_full(m, recs, "cpu", label_smoothing=0.05)
        (l_ref / mass).backward()
        g_ref = {n: p.grad.clone() for n, p in m.named_parameters() if p.requires_grad}

        m.zero_grad(set_to_none=True)
        with mock.patch.object(trainer, "_fork_cache", wraps=trainer._fork_cache) as fork:
            l_fk, n_fk, h_fk = trainer.batch_text_loss(m, recs, "cpu", label_smoothing=0.05, min_prefix=8)
        fork.assert_called_once()
        (l_fk / mass).backward()
        g_fk = {n: p.grad.clone() for n, p in m.named_parameters() if p.requires_grad}

        self.assertEqual((n_ref, h_ref), (n_fk, h_fk))
        self.assertLess(abs(float(l_ref.detach()) - float(l_fk.detach())) / mass, 1e-4)
        tot_num = sum(float((g_ref[n] - g_fk[n]).norm() ** 2) for n in g_ref)
        tot_den = sum(float(g_ref[n].norm() ** 2) for n in g_ref)
        self.assertLess((tot_num ** 0.5) / ((tot_den ** 0.5) + 1e-8), 1e-3)

    def test_prefix_cached_evaluate_matches_uncached(self):
        rng = random.Random(13)
        prefix = [rng.randrange(2, VOCAB) for _ in range(18)]
        recs = []
        for sl in (9, 11, 13, 10, 12):
            suf = [rng.randrange(2, VOCAB) for _ in range(sl)]
            ids = prefix + suf
            weights = [0.0] * (len(prefix) + sl - 3) + [1.0, 2.0, 1.0]
            labels = [t if w > 0.0 else datagen.IGNORE for t, w in zip(ids, weights)]
            recs.append({"input_ids": ids, "labels": labels, "weights": weights})
        m, _ = trainer.wrap(tiny_model(seed=17), self.job(steps=2))
        with mock.patch.object(trainer, "_fork_cache", wraps=trainer._fork_cache) as fork:
            cached = trainer.evaluate(m, recs, "cpu", batch_size=2, min_prefix=8)
        self.assertEqual([call.args[1] for call in fork.call_args_list], [2, 2, 1])
        uncached = trainer.evaluate(m, recs, "cpu", batch_size=2, min_prefix=10**9)
        self.assertEqual(cached["val_records"], uncached["val_records"])
        self.assertAlmostEqual(cached["val_loss"], uncached["val_loss"], places=4)
        self.assertAlmostEqual(cached["val_token_accuracy"], uncached["val_token_accuracy"], places=4)

    def test_example_and_sqrt_loss_norm_and_risk_weights_match_sequential(self):
        recs = [
            {"input_ids": [5, 6, 7, 8, 9, 10, 11, 12], "labels": [-100] * 5 + [10, 11, 12], "weights": [0.0] * 5 + [1.0, 3.0, 1.0], "head": "CLARIFY"},
            {"input_ids": [5, 6, 7, 8, 9, 13, 14, 15, 16, 17, 18], "labels": [-100] * 7 + [15, 16, 17, 18], "weights": [0.0] * 7 + [1.0, 1.0, 3.0, 1.0], "head": "SELECT"},
            {"input_ids": [5, 6, 7, 8, 9, 19, 20, 21, 22], "labels": [-100] * 6 + [20, 21, 22], "weights": [0.0] * 6 + [2.0, 1.0, 1.0], "head": "OPEN"},
        ]
        s = self.job().schedule
        rws = [trainer.example_risk_weight(r, s) for r in recs]
        self.assertEqual(rws, [1.3, 1.0, 1.2])
        for mode in ("example", "sqrt"):
            denom = sum(trainer._effective_mass(r, rw, mode) for r, rw in zip(recs, rws, strict=True))
            m1, _ = trainer.wrap(tiny_model(dtype=torch.float64), self.job())
            m1.zero_grad()
            tot1 = 0.0
            for rec, rw in zip(recs, rws, strict=True):
                loss, _, _ = trainer.record_loss(m1, rec, "cpu", loss_norm=mode, risk_weight=rw)
                (loss / denom).backward()
                tot1 += float(loss.detach()) / denom
            g1 = {n: p.grad.clone() for n, p in m1.named_parameters() if p.grad is not None}

            m2, _ = trainer.wrap(tiny_model(dtype=torch.float64), self.job())
            m2.zero_grad()
            loss2, _, _ = trainer.batch_text_loss(m2, recs, "cpu", loss_norm=mode, risk_weights=rws)
            (loss2 / denom).backward()
            tot2 = float(loss2.detach()) / denom
            max_gdiff = max((p.grad - g1[n]).abs().max().item() for n, p in m2.named_parameters() if p.grad is not None)
            self.assertLess(abs(tot1 - tot2), 1e-5, mode)
            self.assertLess(max_gdiff, 1e-5, mode)

    def test_ema_resume_matches_straight_run_and_evaluate_reports_aggregates(self):
        straight = self.job("ema-s", ema_decay=0.5)
        res_s = self.go(straight, "ws-ema")
        metrics = res_s["metrics"]
        for key in ("val_tok0_accuracy", "val_exact_match", "val_by_slice", "val_by_head", "val_min_prob_hit", "val_min_prob_miss"):
            self.assertIn(key, metrics)
        halted = self.job("ema-h", ema_decay=0.5)
        calls = []

        def stop():
            calls.append(1)
            return len(calls) == 3

        self.assertFalse(self.go(halted, "wa-ema", stop=stop)["done"])
        self.assertTrue(self.go(halted, "wb-ema")["done"])
        a, b = self.adapter_weights(straight), self.adapter_weights(halted)
        for k in a:
            self.assertTrue(torch.equal(a[k], b[k]), k)

    def test_vl_model_prefix_cache_and_one_time_log(self):
        from transformers import Qwen3_5Config, Qwen3_5ForConditionalGeneration, Qwen3_5VisionConfig

        def tiny_vl(seed=5, dtype=torch.float64):
            torch.manual_seed(seed)
            tcfg = Qwen3_5TextConfig(
                vocab_size=VOCAB, hidden_size=32, intermediate_size=64, num_hidden_layers=LAYERS,
                num_attention_heads=4, num_key_value_heads=2, head_dim=8,
                linear_num_value_heads=4, linear_num_key_heads=2, linear_key_head_dim=8, linear_value_head_dim=8,
                layer_types=["linear_attention", "linear_attention", "linear_attention", "full_attention"],
                tie_word_embeddings=True, initializer_range=0.02,
            )
            vcfg = Qwen3_5VisionConfig(
                depth=1, hidden_size=16, intermediate_size=32, num_heads=2, out_hidden_size=32,
                num_position_embeddings=16, patch_size=16, spatial_merge_size=2, temporal_patch_size=2,
            )
            cfg = Qwen3_5Config(
                text_config=tcfg, vision_config=vcfg, image_token_id=VOCAB - 4,
                video_token_id=VOCAB - 3, vision_start_token_id=VOCAB - 2, vision_end_token_id=VOCAB - 1,
                tie_word_embeddings=True,
            )
            return Qwen3_5ForConditionalGeneration(cfg).to(dtype=dtype)

        rng = random.Random(23)
        prefix = [rng.randrange(2, VOCAB - 6) for _ in range(72)]
        recs = []
        for sl in (10, 14, 18):
            ids = prefix + [rng.randrange(2, VOCAB - 6) for _ in range(sl)]
            ws = [0.0] * (len(ids) - 4) + [5.0, 2.0, 1.0, 0.5]
            labs = [t if w > 0.0 else datagen.IGNORE for t, w in zip(ids, ws)]
            recs.append({"input_ids": ids, "labels": labs, "weights": ws, "head": "SELECT"})
        m, _ = trainer.wrap(tiny_vl(), self.job(steps=2))
        with torch.no_grad():
            for n, p in m.named_parameters():
                if "lora_B" in n:
                    p.normal_(0, 0.05)
        m.train()
        denom = sum(trainer._effective_mass(r, 1.0, "example") for r in recs)
        m.zero_grad(set_to_none=True)
        l_ref, n_ref, h_ref = trainer._batch_text_loss_full(m, recs, "cpu", loss_norm="example", risk_weights=[1.0] * 3)
        (l_ref / denom).backward()
        g_ref = {n: p.grad.clone() for n, p in m.named_parameters() if p.requires_grad}
        m.zero_grad(set_to_none=True)
        info = {}
        with mock.patch.object(trainer, "_score_with_prefix_cache", wraps=trainer._score_with_prefix_cache) as spy:
            l_fk, n_fk, h_fk = trainer.batch_text_loss(m, recs, "cpu", loss_norm="example", risk_weights=[1.0] * 3, cache_info=info)
        spy.assert_called_once()
        self.assertTrue(info["active"])
        self.assertEqual(info["kwarg"], "past_key_values")
        self.assertEqual(info["prefix_len"], 72)
        (l_fk / denom).backward()
        self.assertEqual((n_ref, h_ref), (n_fk, h_fk))
        self.assertLess(abs(float(l_ref.detach()) - float(l_fk.detach())) / denom, 1e-4)
        max_gd = max((g_ref[n] - p.grad).abs().max().item() for n, p in m.named_parameters() if p.requires_grad)
        self.assertLess(max_gd, 1e-5)

        long_rows = [{"id": f"p{i}", "render": {"input_ids": r["input_ids"], "weights": r["weights"], "text": ""}} for i, r in enumerate(recs * 2)]
        write_jsonl(self.tmp / "train.jsonl", long_rows)
        logs = []
        job = self.job("pcache-log", steps=3, bs=2, max_len=256)
        trainer.run(job, self.tmp / "w-pcache", base_loader=lambda j, d: tiny_vl(dtype=torch.float32), device="cpu", log=logs.append)
        pcache_lines = [ln for ln in logs if ln.startswith("prefix_cache:")]
        self.assertEqual(len(pcache_lines), 1)
        self.assertIn("active", pcache_lines[0])

    def test_epoch_batcher_and_compute_metrics_false(self):
        n, bs, seed = 11, 4, 17
        batcher = trainer._EpochBatcher(n, bs, seed)
        for step in range(12):
            self.assertEqual(batcher.for_step(step), trainer.batch_for_step(n, bs, seed, step))
        resumed = trainer._EpochBatcher(n, bs, seed)
        for step in (7, 8, 9, 2, 10):
            self.assertEqual(resumed.for_step(step), trainer.batch_for_step(n, bs, seed, step))

        recs = [
            {"input_ids": [5, 6, 7, 8, 9, 10, 11, 12], "labels": [-100] * 5 + [10, 11, 12], "weights": [0.0] * 5 + [2.0, 1.0, 0.5], "head": "SELECT"},
            {"input_ids": [5, 6, 7, 8, 9, 13, 14, 15, 16], "labels": [-100] * 6 + [14, 15, 16], "weights": [0.0] * 6 + [1.0, 1.0, 2.0], "head": "CLARIFY"},
        ]
        m1, _ = trainer.wrap(tiny_model(seed=3, dtype=torch.float64), self.job())
        m1.zero_grad(set_to_none=True)
        l1, n1, h1 = trainer.batch_text_loss(m1, recs, "cpu", compute_metrics=True)
        l1.backward()
        g1 = {k: p.grad.clone() for k, p in m1.named_parameters() if p.grad is not None}

        m2, _ = trainer.wrap(tiny_model(seed=3, dtype=torch.float64), self.job())
        m2.zero_grad(set_to_none=True)
        l2, n2, h2 = trainer.batch_text_loss(m2, recs, "cpu", compute_metrics=False)
        self.assertGreater(n1, 0)
        self.assertEqual((n2, h2), (0, 0))
        self.assertTrue(torch.equal(l1.detach(), l2.detach()))
        l2.backward()
        for k, p in m2.named_parameters():
            if p.grad is not None:
                self.assertTrue(torch.equal(p.grad, g1[k]), k)

        m3, _ = trainer.wrap(tiny_model(seed=4, dtype=torch.float64), self.job())
        m3.zero_grad(set_to_none=True)
        rl1, rn1, _ = trainer.record_loss(m3, recs[0], "cpu", compute_metrics=True)
        rl1.backward()
        rg1 = {k: p.grad.clone() for k, p in m3.named_parameters() if p.grad is not None}

        m4, _ = trainer.wrap(tiny_model(seed=4, dtype=torch.float64), self.job())
        m4.zero_grad(set_to_none=True)
        rl2, rn2, rh2 = trainer.record_loss(m4, recs[0], "cpu", compute_metrics=False)
        self.assertGreater(rn1, 0)
        self.assertEqual((rn2, rh2), (0, 0))
        self.assertTrue(torch.equal(rl1.detach(), rl2.detach()))
        rl2.backward()
        for k, p in m4.named_parameters():
            if p.grad is not None:
                self.assertTrue(torch.equal(p.grad, rg1[k]), k)


if __name__ == "__main__":
    unittest.main()
