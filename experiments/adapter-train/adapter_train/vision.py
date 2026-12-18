"""Expand the image slot into patch tokens for teacher-forced loss and greedy generation."""
from __future__ import annotations

import base64
import io
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import torch
    import transformers


def prepare(
    record: dict, processor: transformers.ProcessorMixin | None, device: str,
) -> tuple[dict[str, torch.Tensor], int | None, int]:
    import torch
    from PIL import Image

    ids = list(record["input_ids"])
    if not (record.get("image_path") or record.get("image_png")):
        return {"input_ids": torch.tensor([ids], device=device)}, None, 0
    if processor is None:
        raise ValueError("image record requires the pinned multimodal processor")
    source = (io.BytesIO(base64.b64decode(record["image_png"], validate=True))
              if record.get("image_png") else record["image_path"])
    with Image.open(source) as image:
        pixels = processor.image_processor(images=[image.convert("RGB")], return_tensors="pt")
    image_token = processor.tokenizer.convert_tokens_to_ids("<|image_pad|>")
    if ids.count(image_token) != 1:
        raise ValueError("image record must contain exactly one image placeholder")
    at = ids.index(image_token)
    merge = processor.image_processor.merge_size
    count = int(pixels["image_grid_thw"][0].prod()) // (merge * merge)
    if count < 1:
        raise ValueError("image processor returned an empty patch grid")
    expanded = ids[:at] + [image_token] * count + ids[at + 1:]
    token_ids = torch.tensor([expanded], device=device)
    inputs = {key: value.to(device) for key, value in pixels.items()}
    inputs.update(input_ids=token_ids, attention_mask=torch.ones_like(token_ids),
                  mm_token_type_ids=token_ids.eq(image_token).int())
    return inputs, at, count
