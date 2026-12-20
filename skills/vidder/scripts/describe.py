# /// script
# requires-python = ">=3.10,<3.14"
# dependencies = ["transformers>=4.57", "torch>=2.7", "torchvision", "accelerate", "pillow"]
#
# [tool.uv.sources]
# torch = { index = "pytorch-cu128", marker = "sys_platform != 'darwin'" }
# torchvision = { index = "pytorch-cu128", marker = "sys_platform != 'darwin'" }
#
# [[tool.uv.index]]
# name = "pytorch-cu128"
# url = "https://download.pytorch.org/whl/cu128"
# explicit = true
# ///
"""describe: answers a question about images with a small open-weight vision model on this computer, for agents whose
own model cannot see images. The default model is Qwen3-VL-2B-Instruct (https://github.com/QwenLM/Qwen3-VL, Apache 2.0),
run by Hugging Face Transformers (https://github.com/huggingface/transformers). It downloads once; images stay local.
"""

import argparse
import os
import sys
import time

os.environ.setdefault("HF_HUB_DISABLE_SYMLINKS_WARNING", "1")
QUESTION = (
    "These are frames from one video, in time order, each after its file name; vidder names a frame fNN_mm-ss.s.jpg "
    "after its time. Describe each frame on its own, say what changes between them with times, and copy any text on "
    "screen exactly."
)


def main() -> None:
    p = argparse.ArgumentParser(prog="describe", description="Describe images with a local vision model.")
    p.add_argument("images", nargs="+", help="image files in time order: frames read better than a contact sheet")
    p.add_argument("--question", "-q", default=QUESTION, help="what to ask about the images")
    p.add_argument("--model", default="Qwen/Qwen3-VL-2B-Instruct", help="a Hugging Face image-text model or a folder")
    p.add_argument("--max-tokens", type=int, default=1024)
    a = p.parse_args()
    for img in a.images:
        if not os.path.isfile(img):
            sys.exit(f"describe: no file at {img}")

    import torch
    from PIL import Image
    from transformers import AutoModelForImageTextToText, AutoProcessor

    gpu = torch.cuda.is_available()
    started = time.time()
    model = AutoModelForImageTextToText.from_pretrained(
        a.model,
        dtype=torch.bfloat16 if gpu else torch.float32,
        device_map="cuda" if gpu else "cpu",
        # Hub kernels need triton, which Windows lacks, and fetch code at load: the plain layers are fast enough here.
        use_kernels=False,
    )
    # About a megapixel per image at most keeps many frames within memory and a CPU run within minutes.
    processor = AutoProcessor.from_pretrained(a.model, size={"shortest_edge": 65536, "longest_edge": 1280 * 28 * 28})
    content = []
    for img in a.images:
        image = Image.open(img).convert("RGB")
        content += [{"type": "text", "text": os.path.basename(img)}, {"type": "image", "image": image}]
    content.append({"type": "text", "text": a.question})
    inputs = processor.apply_chat_template(
        [{"role": "user", "content": content}],
        tokenize=True,
        add_generation_prompt=True,
        return_dict=True,
        return_tensors="pt",
    ).to(model.device)
    with torch.inference_mode():
        out = model.generate(**inputs, max_new_tokens=a.max_tokens, do_sample=False)
    text = processor.batch_decode(out[:, inputs["input_ids"].shape[1] :], skip_special_tokens=True)[0].strip()
    names = ", ".join(os.path.basename(i) for i in a.images)
    print(f"# {a.model} on {'GPU' if gpu else 'CPU'}, {time.time() - started:.0f}s, about {names}:")
    print(text)


if __name__ == "__main__":
    main()
