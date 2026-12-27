"""What a type checker says of a program that uses the package, and what
importing it costs.

mypy reads the package as a program's author does: strictly, and with nothing
said about the package's own files.
"""
from __future__ import annotations

import re
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest
from mypy import api as mypy

ROOT = Path(__file__).resolve().parents[1]
CLIENT = "from litegen import AsyncLiteGenClient, LiteGenClient, is_accepted\nclient = LiteGenClient()\n"


def check(at: Path, programs: dict[str, str], monkeypatch: pytest.MonkeyPatch) -> dict[str, list[str]]:
    """What ``mypy --strict`` says of each program."""
    monkeypatch.setenv("MYPYPATH", str(ROOT))
    for name, source in programs.items():
        (at / f"{name}.py").write_text(source, encoding="utf-8")
    files = [str(at / f"{name}.py") for name in programs]
    out, err, _ = mypy.run(["--strict", "--follow-imports=silent", "--no-error-summary", "--cache-dir", str(at / "cache"), *files])
    assert err == ""
    said: dict[str, list[str]] = {name: [] for name in programs}
    for line in out.splitlines():
        found = re.match(r"(?:.*/)?(\w+)\.py:(\d+): (?:error|note): (.*)", line)
        assert found, line
        said[found[1]].append(f"{found[2]}: {found[3]}")
    return said


def snippets(page: Path) -> dict[str, str]:
    """The page's Python, each piece with the client it speaks of. One that is part of a web app says so."""
    found = re.findall(r"^( *)```python\n(.*?)^ *```", page.read_text(encoding="utf-8"), re.MULTILINE | re.DOTALL)
    pieces = [textwrap.dedent(code) for _, code in found if "@app." not in code]
    assert pieces
    name = re.sub(r"\W", "_", page.stem.lower())
    return {f"{name}_{i}": code if "import LiteGenClient" in code else CLIENT + code for i, code in enumerate(pieces)}


def test_what_the_pages_show_passes_a_strict_checker(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    pages = [ROOT / "README.md", ROOT.parents[1] / "docs" / "async-images.md"]
    programs = {name: code for page in pages for name, code in snippets(page).items()}
    programs |= {f"example_{path.stem}": path.read_text(encoding="utf-8") for path in (ROOT / "examples").glob("*.py")}
    assert len(programs) >= 8
    assert {name: said for name, said in check(tmp_path, programs, monkeypatch).items() if said} == {}


def test_a_checker_knows_what_a_call_takes_and_answers(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    right = """
        image = client.images.generate(model="m", prompt="x", size="1024x1024", end_user="alice", tags=["a"], max_retries=2)
        url: str | None = image["data"][0].get("url")
        clip = client.videos.generate(model="m", prompt="x", duration_seconds=5, interval=5.0, timeout=600, idempotency_key="k").result()
        video: str | None = clip.get("video_url")
        job_id: str = client.videos.generate(model="m", prompt="x").id
        answer = client.images.submit(model="m", prompt="x")
        by_its_name = client.images.wait_for_completion(answer["id"]) if is_accepted(answer) else answer
        by_its_data = answer if "data" in answer else client.images.wait_for_completion(answer["id"])
        pictures: int = len(by_its_name["data"]) + len(by_its_data["data"])
        waited = client.images.wait_for_completion("i")
        percent: int = waited["progress"]
        price: float = client.images.estimate_cost(model="m", prompt="x")["total_cost_usd"]
        rgba: bool = client.models.list()[0]["capabilities"].get("supports_transparent_background", False)
        asks: bool = client.models.get("m")["prompt"].get("required", False)
        budget: float | None = client.limits.set_key("k", {"max_budget_usd": 5, "budget_duration": "30d"}).get("max_budget_usd")
        spent_by: list[str | None] = [row.get("group") for row in client.spend.report(group_by="end_user", tag="a")["data"]]
        healthy: bool = all(provider["healthy"] for provider in client.health.check()["providers"])
        for generation in client.generations.iterate(per_page=100):
            spent: float = generation["cost_usd"]

        async def main() -> None:
            async with AsyncLiteGenClient() as c:
                clip = await c.videos.generate(model="m", prompt="x")
                video: str | None = clip.get("video_url")
                async for update in c.videos.generate(model="m", prompt="x"):
                    percent: int = update["progress"]
                async for log in c.logs.iterate(status="failed"):
                    why: str | None = log.get("error")
    """
    wrong = """
        client.images.generate(modl="m", prompt="x")
        client.images.generate(model="m", sizee=3)
        client.images.generate(model="m", size=3)
        client.images.generate(prompt="x")
        client.images.generate(model="m")["dta"]
        client.images.generate(model="m")["data"][0]["urll"]
        client.videos.generate(model="m", duration=5)
        client.videos.generate(model="m").result()["video_ulr"]
        client.images.segment(model="m", image="x", prompts=[{"type": "circle"}])
        client.images.estimate_cost(model="m", quallity="high")
        client.models.get("m")["promt"]
        client.models.list()[0]["capabilities"]["supports_magic"]
        client.limits.set_key("k", {"max_budget": 5})
        client.spend.report(group_by="customer")
        client.spend.report(customer="alice")
        client.logs.list(status="processing")
        client.health.check()["provider"]
    """
    programs = {"right": CLIENT + textwrap.dedent(right), "wrong": CLIENT + textwrap.dedent(wrong)}
    said = check(tmp_path, programs, monkeypatch)
    assert said["right"] == []
    first = CLIENT.count("\n") + 2
    lines = {int(line.split(":")[0]) for line in said["wrong"]}
    assert lines == set(range(first, first + wrong.count("client."))), said["wrong"]


def test_the_package_passes_its_own_check(tmp_path: Path) -> None:
    said, err, status = mypy.run(["--config-file", str(ROOT / "pyproject.toml"), "--cache-dir", str(tmp_path), str(ROOT / "litegen")])
    assert (status, err) == (0, ""), said


def test_importing_the_package_loads_none_of_the_generated_classes() -> None:
    program = "import sys, litegen; print(*(m for m in sys.modules if m.startswith('litegen._generated')))"
    assert subprocess.run([sys.executable, "-c", program], cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip() == ""


def test_the_names_it_had_of_them_are_there_when_asked_for() -> None:
    import litegen
    from litegen._generated import models

    assert len(litegen._GENERATED) == 46
    for name in litegen._GENERATED:
        assert getattr(litegen, name) is getattr(models, name)
    everything: dict[str, object] = {}
    exec("from litegen import *", everything)
    assert set(litegen.__all__) <= set(everything)
    with pytest.raises(AttributeError, match="module 'litegen' has no attribute 'LiteGenClientt'"):
        litegen.LiteGenClientt
