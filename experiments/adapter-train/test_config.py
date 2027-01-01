import unittest

from adapter_train import config

REV = "a" * 40


def job(**over):
    obj = {"name": "adapter-v1", "base": {"model": "Qwen/Qwen3.5-0.8B", "revision": REV},
           "data": {"train": "s3://b/train.jsonl.zst"}, "checkpoints": "s3://b/ckpt", "outputs": "s3://b/out"}
    obj.update(over)
    return obj


class ConfigTest(unittest.TestCase):
    def test_a_minimal_job_gets_the_defaults(self):
        j = config.parse(job())
        self.assertEqual(j.lora.targets, config.DEFAULT_TARGETS)
        self.assertNotIn("in_proj_a", j.lora.targets)  # skipped by default
        self.assertNotIn("in_proj_b", j.lora.targets)
        self.assertEqual((j.base_weights, j.lora.rank), ("hf", 16))
        self.assertEqual(j.schedule.label_smoothing, 0.0)
        self.assertEqual(j.schedule.weight_decay, 0.01)
        self.assertEqual(j.schedule.lr_min_ratio, 0.02)
        self.assertEqual(j.schedule.loss_norm, "example")
        self.assertEqual(j.schedule.clarify_weight, 1.3)
        self.assertEqual(j.schedule.open_weight, 1.2)
        self.assertEqual(j.schedule.ema_decay, 0.0)
        self.assertIsNone(j.val)

    def test_the_default_targets_are_the_shippable_ones_less_the_opt_in_pair(self):
        self.assertEqual(set(config.DEFAULT_TARGETS), set(config.SHIPPABLE) - set(config.OPT_IN))
        self.assertEqual(len(config.DEFAULT_TARGETS), 10)

    def test_embeddings_and_the_head_are_refused_with_a_reason(self):
        for t in ("embed_tokens", "lm_head"):
            with self.assertRaisesRegex(config.ConfigError, "never a target"):
                config.parse(job(lora={"targets": ["q_proj", t]}))

    def test_a_module_the_converter_cannot_ship_is_refused(self):
        for t in ("conv1d", "visual_proj", "input_layernorm", "o_projj"):
            with self.assertRaisesRegex(config.ConfigError, "can ship"):
                config.parse(job(lora={"targets": [t]}))

    def test_the_small_gates_are_allowed_when_asked_for(self):
        j = config.parse(job(lora={"targets": ["in_proj_a", "in_proj_b", "q_proj"]}))
        self.assertEqual(j.lora.targets, ("in_proj_a", "in_proj_b", "q_proj"))

    def test_the_regex_matches_the_language_model_and_nothing_else(self):
        import re

        rx = re.compile(config.target_regex(config.DEFAULT_TARGETS))
        yes = ["model.layers.3.self_attn.q_proj", "model.language_model.layers.0.linear_attn.in_proj_qkv", "model.layers.12.mlp.down_proj",
               "base_model.model.model.layers.5.linear_attn.out_proj"]
        no = ["model.embed_tokens", "lm_head", "model.layers.3.linear_attn.in_proj_a", "model.layers.3.linear_attn.in_proj_b",
              "model.visual.blocks.0.attn.qkv", "model.visual.blocks.0.attn.proj", "model.layers.3.input_layernorm",
              "model.layers.3.linear_attn.conv1d", "model.layers.3.mlp.down_proj.base_layer"]
        for name in yes:
            self.assertTrue(rx.fullmatch(name), name)
        for name in no:
            self.assertFalse(rx.fullmatch(name), name)

    def test_a_branch_is_not_a_revision(self):
        for rev in ("main", "v1", "abc123", "A" * 40):
            with self.assertRaisesRegex(config.ConfigError, "commit hash"):
                config.parse(job(base={"model": "Qwen/Qwen3.5-0.8B", "revision": rev}))

    def test_unknown_keys_are_refused_at_every_level(self):
        for bad in (job(extra=1), job(lora={"rnak": 8}), job(train={"stepz": 3}), job(data={"train": "x", "test": "y"})):
            with self.assertRaisesRegex(config.ConfigError, "unknown key"):
                config.parse(bad)

    def test_there_is_no_knob_for_new_tokens_or_embeddings(self):
        for key in ("modules_to_save", "new_tokens", "resize_embeddings", "train_embeddings"):
            with self.assertRaises(config.ConfigError):
                config.parse(job(lora={key: True}))

    def test_locations_are_a_path_s3_or_gs(self):
        config.parse(job(checkpoints="/mnt/ckpt", outputs="gs://b/out"))
        for bad in ("ftp://b/x", "s3://", "  "):
            with self.assertRaises(config.ConfigError):
                config.parse(job(outputs=bad))

    def test_the_phones_own_weights_need_the_file(self):
        with self.assertRaisesRegex(config.ConfigError, "needs base.gguf"):
            config.parse(job(base={"model": "m", "revision": REV, "weights": "q4_0_dequantised"}))
        with self.assertRaisesRegex(config.ConfigError, "only read with"):
            config.parse(job(base={"model": "m", "revision": REV, "gguf": "x.gguf"}))
        config.parse(job(base={"model": "m", "revision": REV, "weights": "q4_0_dequantised", "gguf": "s3://b/q.gguf"}))

    def test_numbers_are_checked(self):
        for lora in ({"rank": 0}, {"rank": 1000}, {"alpha": 0}, {"dropout": 1.0}, {"rank": True}):
            with self.assertRaises(config.ConfigError):
                config.parse(job(lora=lora))
        with self.assertRaises(config.ConfigError):
            config.parse(job(train={"eval_every": 5}))  # no val set

    def test_invalid_schedule_is_refused_even_with_validation_data(self):
        for key, value in (("grad_clip", -1), ("lr", True), ("lr", float("inf")), ("grad_clip", float("nan")),
                           ("seed", "abc"), ("seed", 2**64), ("warmup", -1), ("eval_every", -1), ("eval_every", 1.5),
                           ("label_smoothing", -0.1), ("label_smoothing", 1.0), ("label_smoothing", True),
                           ("label_smoothing", float("nan")), ("label_smoothing", float("inf")),
                           ("weight_decay", -0.01), ("weight_decay", True), ("weight_decay", float("inf")),
                           ("lr_min_ratio", -0.1), ("lr_min_ratio", 1.1), ("lr_min_ratio", True),
                           ("loss_norm", "mean"), ("loss_norm", 1),
                           ("clarify_weight", 0.0), ("clarify_weight", -1.0), ("clarify_weight", True),
                           ("open_weight", 0.0), ("open_weight", float("nan")),
                           ("ema_decay", -0.1), ("ema_decay", 1.0), ("ema_decay", True)):
            with self.subTest(key=key, value=value), self.assertRaisesRegex(config.ConfigError, key):
                config.parse(job(data={"train": "train", "val": "val"}, train={key: value}))

    def test_label_smoothing_in_unit_interval_is_accepted(self):
        for value in (0, 0.0, 0.05, 0.5):
            with self.subTest(value=value):
                j = config.parse(job(train={"label_smoothing": value}))
                self.assertEqual(j.schedule.label_smoothing, value)

    def test_phase_b_schedule_knobs_are_accepted(self):
        j = config.parse(job(train={
            "weight_decay": 0.0,
            "lr_min_ratio": 0.1,
            "loss_norm": "sqrt",
            "clarify_weight": 1.5,
            "open_weight": 1.1,
            "ema_decay": 0.99,
        }))
        self.assertEqual(j.schedule.loss_norm, "sqrt")
        self.assertEqual(j.schedule.lr_min_ratio, 0.1)
        self.assertEqual(j.schedule.ema_decay, 0.99)

    def test_the_digest_ignores_key_order(self):
        a = config.loads('{"name":"n","base":{"model":"m","revision":"%s"},"data":{"train":"x"},"checkpoints":"c","outputs":"o"}' % REV)
        b = config.loads('{"outputs":"o","checkpoints":"c","data":{"train":"x"},"base":{"revision":"%s","model":"m"},"name":"n"}' % REV)
        self.assertEqual(a.digest(), b.digest())
        self.assertRaises(config.ConfigError, config.loads, "{not json")


    def test_vision_encoder_targets_are_refused(self):
        for target in ("visual", "vision", "patch_embed", "merger", "mmproj"):
            with self.assertRaisesRegex(config.ConfigError, "frozen"):
                config.parse(job(lora={"targets": ["q_proj", target]}))


if __name__ == "__main__":
    unittest.main()
