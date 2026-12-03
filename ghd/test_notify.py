import os
import pathlib
import pty
import shlex

import pytest

NOTIFY = pathlib.Path(__file__).parent / "notify"


def terminal_output(command, env):
    pid, master = pty.fork()
    if pid == 0:
        os.execve("/bin/sh", ["sh", "-c", command], env)
    output = b""
    while True:
        try:
            chunk = os.read(master, 4096)
        except OSError:
            break
        if not chunk:
            break
        output += chunk
    _, status = os.waitpid(pid, 0)
    return output, os.waitstatus_to_exitcode(status)


@pytest.mark.parametrize("term_program, alert", [
    ("rex", b"\x1b]7501;state=done:app=ghd:"),
    ("ghostty", b"\a"),
])
def test_inbox_alert_reaches_the_terminal_through_captured_output(term_program, alert):
    env = {key: value for key, value in os.environ.items() if key not in ("TMUX", "REX_BLOCK")}
    env["TERM_PROGRAM"] = term_program
    command = f"{shlex.quote(str(NOTIFY))} done 'ada asked for your review' > /dev/tty"
    output, code = terminal_output(f"({command}) | cat", env)
    assert code == 0, output
    assert alert in output
