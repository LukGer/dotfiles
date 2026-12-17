"""Screenshots attached to findings: what type they are, and where GitHub hosts them."""
from __future__ import annotations

import json
import subprocess
import urllib.parse
import urllib.request

SIGNATURES = ((b"\x89PNG", "png"), (b"\xff\xd8\xff", "jpeg"), (b"GIF8", "gif"))


def extension(data: bytes) -> str:
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "webp"
    for signature, name in SIGNATURES:
        if data.startswith(signature):
            return name
    raise ValueError("not a PNG, JPEG, GIF or WebP picture")


def gh(*args: str) -> str:
    return subprocess.run(["gh", *args], capture_output=True, text=True, check=True).stdout.strip()


def upload(repo: str, path: str, name: str) -> str:
    """Host a local picture on GitHub as `gh pr comment --attach` does, and return its URL."""
    data = open(path, "rb").read()
    kind = extension(data)
    query = urllib.parse.urlencode({
        "name": f"{name}.{kind}", "content_type": f"image/{kind}", "repository_id": gh("api", f"repos/{repo}", "--jq", ".id"),
    })
    request = urllib.request.Request(f"https://uploads.github.com/user-attachments/assets?{query}", data=data, method="POST", headers={
        "Authorization": f"Bearer {gh('auth', 'token')}",
        "Content-Type": "application/octet-stream",
        "Accept": "application/vnd.github+json",
    })
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)["url"]


def markdown(pictures: list[dict]) -> str:
    """The hosted pictures side by side, each under its label."""
    hosted = [picture for picture in pictures if picture.get("url")]
    if not hosted:
        return ""
    cells = lambda values: "| " + " | ".join(values) + " |"
    return "\n".join([
        cells([picture["label"] for picture in hosted]),
        cells(["---"] * len(hosted)),
        cells([f"![{picture['label']}]({picture['url']})" for picture in hosted]),
    ])
