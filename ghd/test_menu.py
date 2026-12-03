import fcntl
import json
import os
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import termios
import time
import uuid

import pytest


ROOT = Path(__file__).resolve().parent.parent


@pytest.fixture(scope="module", autouse=True)
def built_review_screen():
    # The test's empty MISE_DATA_DIR has no Go toolchain, so build with the real one first.
    subprocess.run([str(ROOT / "ghd/tui")], capture_output=True, timeout=600)


@pytest.mark.skipif(any(not shutil.which(name) for name in ("tmux", "glow")),
                    reason="needs tmux and glow")
@pytest.mark.parametrize("key, instructions, tool, paragraphs, action, response, terminal, agent_fails", [
    (b"\x1b", "", None, 0, None, None, "ghostty", False),
    (b"q", "", None, 0, None, None, "ghostty", False),
    (b"1", "", "opencode", 1, b"p", b"nothing selected", "ghostty", False),
    (b"2", "quality only, skip gen/", "opencode", 80, b"c", b"CONVERSATION-READY", "rex", False),
    (b"1", "", "opencode", 0, None, None, "rex", True),
])
def test_review_menu_waits_for_selection_before_returning_to_dashboard(
    tmp_path, key, instructions, tool, paragraphs, action, response, terminal, agent_fails,
):
    tmux = ["tmux", "-L", f"ghd-test-{uuid.uuid4().hex}"]
    record = tmp_path / "calls.jsonl"
    stub = tmp_path / "stub"
    stub.write_text("""#!/usr/bin/env python3
import json, os, pathlib, sys, termios, time
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
if name == 'opencode' and args[:1] == ['models']:
    print('openai/gpt-6.2-sol\\nopenai/gpt-6.1-terra\\nopenai/gpt-6-luna\\nclaude-agent/opus\\nclaude-agent/sonnet\\nclaude-agent/haiku')
    sys.exit(0)
with open(os.environ['CALLS'], 'a') as f:
    f.write(json.dumps([name, *args]) + '\\n')
if name == 'gh':
    if args[:1] == ['api']:
        pull = {'title': 'A review', 'body': '', 'user': {'login': 'author'}, 'head': {'ref': 'feature'}, 'base': {'ref': 'main'}}
        print(json.dumps([pull] if next(a for a in args if a.startswith('repos/')).split('/')[-1].isdigit() else [[]]))
    else:
        print('A review\\tauthor\\t1234567890\\tmain')
elif name == 'git':
    if not os.environ['CHECK_CLEANUP']:
        sys.exit(1)
    if 'get-url' in args:
        print('https://github.com/owner/repo')
    elif 'worktree' in args:
        action = args[args.index('worktree') + 1]
        if action == 'add':
            pathlib.Path(args[-2]).mkdir(parents=True)
        elif action == 'move':
            pathlib.Path(args[-2]).rename(args[-1])
        elif action == 'remove':
            gate = pathlib.Path(os.environ['RELEASE_CLEANUP'])
            deadline = time.monotonic() + 10
            while not gate.exists():
                assert time.monotonic() < deadline, 'cleanup was not released'
                time.sleep(.01)
            pathlib.Path(args[-1]).rmdir()
            gate.with_name('cleanup-done').touch()
elif name == 'opencode':
    if args[0] in ('--session', '--resume'):
        print('CONVERSATION-READY', flush=True)
        sys.exit(0)
    print('REVIEW-RUNNING', flush=True)
    deadline = time.monotonic() + 5
    while not pathlib.Path(os.environ['RELEASE_AGENT']).exists():
        assert time.monotonic() < deadline, 'agent was never released'
        time.sleep(.01)
    if os.environ['AGENT_FAIL'] == '1':
        sys.exit(1)
    for line in args[-1].splitlines():
        if line.startswith(('review_file: ', 'findings_file: ')):
            file = pathlib.Path(line.split(': ', 1)[1])
            file.write_text('# REVIEW-READY\\n\\n' + 'Review paragraph.\\n\\n' * int(os.environ['REVIEW_PARAGRAPHS'])
                            + 'REVIEW-END\\n' if file.suffix == '.md' else '{"tldr": "stub", "findings": []}')
elif name == 'glow':
    assert termios.tcgetattr(sys.stdin.fileno())[3] & termios.ECHO, 'input was not restored'
    os.execv(os.environ['REAL_GLOW'], ['glow', *args])
""")
    stub.chmod(0o755)
    for name in ("osascript", "gh", "git", "opencode", "glow"):
        (tmp_path / name).symlink_to(stub)
    env = {**os.environ, "PATH": f"{tmp_path}:{os.environ['PATH']}", "TERM": "xterm-256color",
           "MISE_DATA_DIR": str(tmp_path / "mise"),  # zshenv puts mise's shims first; keep stubbed tools ahead of installed tools
           "CALLS": str(record), "GHD_STORE": str(tmp_path / "reviews"),
           "RELEASE_AGENT": str(tmp_path / "release"),
           "REAL_GLOW": shutil.which("glow"), "REVIEW_PARAGRAPHS": str(paragraphs),
           "AGENT_FAIL": str(int(agent_fails)),
           "CHECK_CLEANUP": "1" if tool and not agent_fails else "",
           "RELEASE_CLEANUP": str(tmp_path / "release-cleanup"),
           "HOME": str(tmp_path), "XDG_CACHE_HOME": os.environ.get("XDG_CACHE_HOME", str(Path.home() / ".cache")),
           "PAGER": "less -R", "LESS": "",
           "GHD_CODE_DIR": str(tmp_path / "missing")}
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    client = menu = None

    def command(*args):
        return subprocess.check_output([*tmux, *args], env=env, text=True).strip()

    try:
        command("-f", str(ROOT / "ghd/tmux.conf"), "new-session", "-d", "-s", "test", "sleep", "60")
        client = subprocess.Popen([*tmux, "attach", "-t", "test"], stdin=slave, stdout=slave, stderr=slave, env=env)
        deadline = time.monotonic() + 5
        while not command("list-clients"):
            assert time.monotonic() < deadline, "client did not attach"
            time.sleep(.01)
        menu = subprocess.Popen(
            [str(ROOT / "bin/ghd"), "review", "owner/repo", "42"],
            env={**env, "TMUX": command("display-message", "-p", "#{socket_path},#{pid},0"),
                 "TERM_PROGRAM": terminal},
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        output = b""
        deadline = time.monotonic() + 5
        while not all(label in output for label in (b"openai/gpt-6.2-sol", b"claude-agent/opus", b"Other model", b"Past reviews", b"Post to GitHub")):
            assert time.monotonic() < deadline, "menu did not draw all choices"
            if select.select([master], [], [], .05)[0]:
                output += os.read(master, 65536)
        time.sleep(.05)
        assert menu.poll() is None, "menu returned before selection; dashboard can repaint over it"
        os.write(master, key)
        if tool:
            output = b""
            deadline = time.monotonic() + 5
            while b"Instructions" not in output:
                assert time.monotonic() < deadline, f"choosing a model did not ask for instructions: {output[-800:]!r}"
                if select.select([master], [], [], .05)[0]:
                    output += os.read(master, 65536)
            os.write(master, instructions.encode() + b"\r")
            menu.communicate(timeout=5)
            assert menu.returncode == 0, "the menu did not close once the review started"

            def review_window():
                rows = command("list-windows", "-F", "#{window_id}\t#{@ghd_review}\t#{@ghd_state}").splitlines()
                return next((row.split("\t") for row in rows if "\towner/repo#42\t" in row), None)

            deadline = time.monotonic() + 5
            while not review_window() or review_window()[2] != "working":
                assert time.monotonic() < deadline, f"no working review window: {review_window()}"
                time.sleep(.05)
            window = review_window()[0]
            command("select-window", "-t", window)
            output = b""
            deadline = time.monotonic() + 5
            while b"REVIEW-RUNNING" not in output:
                assert time.monotonic() < deadline, "review did not start"
                if select.select([master], [], [], .05)[0]:
                    output += os.read(master, 65536)
            if terminal == "rex":
                assert b"\x1b]7501;state=working:app=ghd:" in output, "Working status did not reach Rex"
            os.write(master, b"ignored-input\np\n")
            if select.select([master], [], [], .1)[0]:
                output += os.read(master, 65536)
            assert b"ignored-input" not in output, "typing was echoed during the review"
            (tmp_path / "release").touch()
            if agent_fails:
                deadline = time.monotonic() + 5
                while b"Press any key" not in output:
                    assert time.monotonic() < deadline, f"failure did not reach the review launcher: {output[-800:]!r}"
                    if select.select([master], [], [], .05)[0]:
                        output += os.read(master, 65536)
                assert output.count(b"\x1b]7501;state=error:app=ghd:") == 1
                assert review_window()[2] == "error"
                os.write(master, b"q")
                deadline = time.monotonic() + 5
                while review_window():
                    assert time.monotonic() < deadline, "the failed review's window stayed open"
                    time.sleep(.05)
                return
            deadline = time.monotonic() + 15
            while b"p post" not in output:
                assert time.monotonic() < deadline, f"the review screen did not open after the review: {output[-800:]!r}"
                if select.select([master], [], [], .05)[0]:
                    output += os.read(master, 65536)
            if terminal == "rex":
                assert b"\x1b]7501;state=done:app=ghd:" in output, "Done status did not reach Rex"
            else:
                assert b"\a" in output, "completion bell did not reach the outer terminal"

            def expect(text, failure):
                nonlocal output
                deadline = time.monotonic() + 10
                while text not in output:
                    assert time.monotonic() < deadline, f"{failure}: {output[-800:]!r}"
                    if select.select([master], [], [], .05)[0]:
                        output += os.read(master, 65536)

            assert b"nothing selected" not in output, "queued typing chose to post"
            assert review_window()[2] == "done", "posting should remain a user choice"
            os.write(master, b"\t")
            expect(b"REVIEW-READY", "tab did not show the review text")
            os.write(master, b"\t")
            os.write(master, action)
            output = b""
            expect(response, "action required Enter after its shortcut")
            expect(b"p post", "action did not return to the review screen")
            os.write(master, b"q")
            deadline = time.monotonic() + 5
            while review_window():
                assert time.monotonic() < deadline, "closing the review left its window open"
                time.sleep(.05)
        else:
            stdout, stderr = menu.communicate(timeout=5)
            assert menu.returncode == 0, stderr.decode()
        if tool:
            calls = [json.loads(line) for line in record.read_text().splitlines()]
            checkout = next(Path(args[-2]) for name, *args in calls if name == "git" and "add" in args)
            assert not checkout.exists(), "saved reviews could still reopen the worktree"
            (tmp_path / "release-cleanup").touch()
            deadline = time.monotonic() + 5
            while not (tmp_path / "cleanup-done").exists():
                assert time.monotonic() < deadline, "worktree cleanup did not finish after the review closed"
                time.sleep(.01)
            brief = next(args for name, *args in calls if name == tool)[-1]
            assert ("Instructions from the human" in brief) == bool(instructions)
            assert brief.endswith(instructions)
            assert not any(name == "osascript" for name, *_ in calls)
        else:
            assert not record.exists()
    finally:
        (tmp_path / "release-cleanup").touch()
        subprocess.run([*tmux, "kill-server"], env=env, capture_output=True)
        for process in (menu, client):
            if process and process.poll() is None:
                process.kill()
                process.wait(timeout=5)
        os.close(master)
        os.close(slave)
