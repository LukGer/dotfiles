import importlib.util
import json
from pathlib import Path
import subprocess
import sys

import pytest

spec = importlib.util.spec_from_file_location("chat", Path(__file__).with_name("chat.py"))
chat = importlib.util.module_from_spec(spec)
spec.loader.exec_module(chat)


@pytest.mark.parametrize("model", ["openai/gpt-6.2-sol#high", "claude-agent/opus#high"])
@pytest.mark.parametrize("diff", ["+changed line", "+large diff\n" * 50000])
def test_pr_chat_supplies_snapshot_without_putting_large_diffs_in_arguments(monkeypatch, model, diff):
    view = {"title": "Example", "body": "PR requirements", "url": "https://github.com/o/r/pull/1",
            "headRefName": "feature", "baseRefName": "main", "headRefOid": "abc"}
    def run(command, **kwargs):
        return subprocess.CompletedProcess(command, 0, stdout=json.dumps(view) if command[2] == "view" else diff)

    calls = []
    def call(command, *, cwd, **kwargs):
        calls.append(command)
        assert command[0] == "opencode" and "--standalone" not in command
        assert "stdin" not in kwargs
        config = json.loads((cwd / "opencode.json").read_text())
        assert config["default_agent"] == "ghd-chat"
        assert config["model"] == model
        snapshot = (cwd / config["instructions"][0]).read_text()
        assert diff in snapshot and "PR requirements" in snapshot and "Head when loaded: abc" in snapshot
        return 0

    monkeypatch.setattr(chat.subprocess, "run", run)
    monkeypatch.setattr(chat.subprocess, "call", call)
    monkeypatch.setattr(sys, "argv", ["ghd chat", "o/r", "1", "--model", model])
    assert chat.main() == 0
    assert len(calls) == 1
    assert sum(map(len, calls[0])) < 1000


@pytest.mark.parametrize("session", [None, "ses_previous"])
def test_desktop_chat_continues_session(monkeypatch, session, capsys):
    def run(command, **kwargs):
        if command[0] == "opencode":
            assert ("--session" in command) == bool(session)
            assert kwargs["input"] == "Explain this"
            events = [{"sessionID": "ses_test", "type": "text", "part": {"text": word}} for word in ["First", "Second"]]
            return subprocess.CompletedProcess(command, 0, stdout="\n".join(map(json.dumps, events)))
        view = dict(title="PR", body="", url="", headRefName="b", baseRefName="a", headRefOid="abc")
        return subprocess.CompletedProcess(command, 0, stdout=json.dumps(view))

    monkeypatch.setattr(chat.subprocess, "run", run)
    monkeypatch.setattr(sys, "argv", ["ghd chat", "o/r", "1", "--model", "m", "--ask", "Explain this"] + (["--session", session] if session else []))
    assert chat.main() == 0
    assert json.loads(capsys.readouterr().out) == {"session": "ses_test", "answer": "First\n\nSecond"}
