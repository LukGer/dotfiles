import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess

import pytest


ROOT = Path(__file__).resolve().parent.parent


@pytest.fixture
def cli(tmp_path):
    stub = tmp_path / "stub"
    stub.write_text("""#!/usr/bin/env python3
import json, os, pathlib, shlex, subprocess, sys
DEFAULT_MODELS = ["openai/gpt-6.2-sol", "openai/gpt-6.2-sol-fast", "openai/gpt-6.1-terra", "openai/gpt-6.1-terra-fast",
                  "openai/gpt-6-luna", "openai/gpt-6-luna-fast", "claude-agent/opus", "claude-agent/sonnet", "claude-agent/haiku",
                  "vercel/alibaba/qwen3.8-max"]
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
if name == 'opencode' and args[:1] == ['models']:
    print(os.environ.get('MODELS', '\\n'.join(DEFAULT_MODELS)))
    sys.exit(0)
with open(os.environ['CALLS'], 'a') as f:
    f.write(json.dumps([name, *args]) + '\\n')
if name == 'osascript':
    sys.stdin.read()
elif name == 'gh':
    if args[:1] == ['api']:
        endpoint = next(a for a in args if a.startswith('repos/'))
        pull = {'title': 'A review', 'body': 'Closes ABC-1', 'user': {'login': 'author'}, 'head': {'ref': 'feature'}, 'base': {'ref': 'main'}}
        print(json.dumps([pull] if endpoint.split('/')[-1].isdigit() else [[]]))
    else:
        print('A review\\tauthor\\t' + os.environ.get('PR_HEAD', '1234567890') + '\\tmain')
elif name == 'git':
    if os.environ.get('REAL_GIT'):
        os.execv(os.environ['REAL_GIT'], ['git', *args])
    sys.exit(1)
elif name == 'fzf':
    print(os.environ.get('MENU_CHOICE', ''))
elif name == 'tmux':
    if args[0] == '-L' and os.environ.get('TMUX'):
        sys.exit(91)
    if os.environ.get('TMUX_FAIL'):
        sys.exit(1)
    child_env = {**os.environ, 'TERM_PROGRAM': 'tmux'}
    if args == ['list-commands', 'new-pane'] and not os.environ.get('TMUX_LEGACY'):
        print('new-pane (newp)')
    elif args[0] == 'display-popup' and os.environ.get('MENU_CHOICE') and ' menu ' in args[-1]:
        pathlib.Path(shlex.split(args[-1])[-1]).write_text(os.environ['MENU_CHOICE'])
    elif args[0] == 'display-popup' and ' screen ' in args[-1]:
        with open(os.environ['CALLS'], 'a') as f:
            f.write(json.dumps(['screen-request', json.loads(pathlib.Path(shlex.split(args[-1])[-2]).read_text())]) + '\\n')
        if os.environ.get('SCREEN_CHOICE'):
            pathlib.Path(shlex.split(args[-1])[-1]).write_text(json.dumps({'index': int(os.environ['SCREEN_CHOICE'])}))
    elif args[0] == 'new-window':
        print('@7')
    elif args[0] == 'display-popup' and os.environ.get('RUN_POPUP'):
        sys.exit(subprocess.call(args[-1], shell=True, env=child_env))
elif name == 'opencode':
    with open(os.environ['CALLS'], 'a') as f:
        f.write(json.dumps(['agent-progress', os.environ.get('GHD_PROGRESS', '')]) + '\\n')
    if os.environ.get('CHECK_AGENT_INPUT'):
        with open(os.environ['CALLS'], 'a') as f:
            f.write(json.dumps(['agent-input', sys.stdin.read()]) + '\\n')
    if os.environ.get('AGENT_FAIL'):
        sys.exit(1)
    if not os.environ.get('MISSING_OUTPUT'):
        for line in args[-1].splitlines():
            for field in ('review_file: ', 'findings_file: '):
                if line.startswith(field):
                    pathlib.Path(line[len(field):]).write_text(os.environ.get('FINDINGS', '{"tldr": "stub", "findings": []}'))
""")
    stub.chmod(0o755)
    for command in ("tmux", "osascript", "fzf", "gh", "git", "opencode", "glow"):
        (tmp_path / command).symlink_to(stub)
    calls_file = tmp_path / "calls.jsonl"
    env = {
        **os.environ,
        "PATH": f"{tmp_path}:{ROOT / 'bin'}:{os.environ['PATH']}",
        "CALLS": str(calls_file),
        "TERM_PROGRAM": "ghostty",
        "TMUX": "/tmp/ghd-test,1,0",
        "GHD_STORE": str(tmp_path / "reviews"),
        "GHD_CODE_DIR": str(tmp_path / "clones"),
        "MISE_DATA_DIR": str(tmp_path / "mise"),  # zshenv puts mise's shims first; keep stubbed tools ahead of installed tools
    }

    def run(*args, input_text="x", **overrides):
        calls_file.write_text("")
        result = subprocess.run(
            [str(ROOT / "bin/ghd"), *args], env={**env, **overrides},
            input=input_text, text=True, capture_output=True, timeout=10,
        )
        calls = [json.loads(line) for line in calls_file.read_text().splitlines()]
        return result, calls

    return run


def key_command(key):
    keys = json.loads((ROOT / "ghd/reviewtui/keys.json").read_text())
    return shlex.split(next(k["command"] for k in keys if k["key"] == key))


def floating_command(calls):
    args = next(args for name, *args in calls if name == "tmux" and "new-pane" in args and ";" in args)
    return shlex.split(args[-1])


def test_f_key_opens_a_floating_review_menu(cli):
    command = [arg.replace("{{.RepoName}}", "owner/repo").replace("{{.PrNumber}}", "42")
               for arg in key_command("f")]
    assert command[:3] == ["tmux", "run-shell", "-b"]
    review_command = shlex.split(command[3])
    assert review_command == ["ghd", "review", "owner/repo", "42"]
    result, calls = cli(*review_command[1:])
    assert result.returncode == 0, result.stderr
    menus = [args for name, *args in calls if name == "tmux" and args[0] == "display-popup"]
    assert len(menus) == 1, calls
    assert menus[0][menus[0].index("-w") + 1] == "72"
    assert menus[0][menus[0].index("-h") + 1] == "16"
    assert shlex.split(menus[0][-1])[:2] == [str(ROOT / "ghd/tui"), "menu"]
    assert not any(name in ("fzf", "osascript") for name, *_ in calls)


@pytest.mark.parametrize("key", ["E", "ctrl+o"])
def test_picker_keys_open_popups(cli, key):
    command = [arg.replace("{{.RepoName}}", "owner/repo").replace("{{.PrNumber}}", "42")
               for arg in key_command(key)]
    result, calls = cli(*command[1:])
    assert result.returncode == 0, result.stderr
    popups = [args for name, *args in calls if name == "tmux" and args[0] == "display-popup"]
    assert len(popups) == 1, calls
    assert "-E" in popups[0]
    assert not any(name == "osascript" for name, *_ in calls)


def test_dashboard_starts_in_its_own_tmux_even_from_another_session(cli):
    result, calls = cli("start")
    assert result.returncode == 0, result.stderr
    launches = [args for name, *args in calls if name == "tmux"]
    assert len(launches) == 1, calls
    args = launches[0]
    assert args[0] == "-L"
    assert "new-session" in args and "-A" not in args
    assert str(ROOT / "ghd/inbox") in args
    assert not any(name == "osascript" for name, *_ in calls)


@pytest.mark.parametrize("terminal", ["ghostty", "Apple_Terminal"])
@pytest.mark.parametrize("exit_code", [0, 1])
def test_dashboard_runs_in_the_calling_terminal(cli, terminal, exit_code):
    result, calls = cli("start", TERM_PROGRAM=terminal, TMUX_FAIL="1" if exit_code else "")
    assert result.returncode == exit_code, result.stderr
    assert len(calls) == 1, calls
    name, *args = calls[0]
    assert name == "tmux"
    assert f"TERM_PROGRAM={terminal}" in args


@pytest.mark.parametrize("model", ["openai/gpt-6.2-sol#high", "claude-agent/opus#high"])
def test_review_finishes_without_an_interactive_agent_prompt(cli, model):
    result, calls = cli("review", "owner/repo", "42", "opencode", model)
    assert result.returncode == 0, result.stderr
    args = next(args for name, *args in calls if name == "opencode")
    assert "run" in args
    assert args[args.index("--model") + 1] == model
    assert args[args.index("--agent") + 1] == "pr-review"
    assert "--standalone" not in args, "a private server shares the session store but not its sessions"
    assert "--auto" not in args
    assert args[args.index("--format") + 1] == "json"


@pytest.mark.parametrize("tool", ["opencode"])
def test_review_brief_names_the_gathered_packet(cli, tool):
    result, calls = cli("review", "owner/repo", "42", tool)
    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == tool)[-1]
    packet = next(line.removeprefix("packet: ") for line in brief.splitlines() if line.startswith("packet: "))
    text = Path(packet).read_text()
    assert text.startswith("# owner/repo#42 A review") and "Jira: ABC-1" in text and "## Diff" in text


@pytest.mark.parametrize("tool", ["opencode"])
def test_review_progress_is_recorded_next_to_the_review(cli, tool):
    result, calls = cli("review", "owner/repo", "42", tool)
    assert result.returncode == 0, result.stderr
    agent = next(args for name, *args in calls if name == tool)
    findings = next(line.removeprefix("findings_file: ") for line in agent[-1].splitlines()
                    if line.startswith("findings_file: "))
    assert [args for name, *args in calls if name == "agent-progress"] == [[findings.removesuffix(".findings") + ".progress"]]


@pytest.mark.parametrize("tool", ["opencode"])
def test_running_reviewer_cannot_consume_user_input(cli, tool):
    result, calls = cli("review", "owner/repo", "42", tool,
                        CHECK_AGENT_INPUT="1", input_text="\n")
    assert result.returncode == 0, result.stderr
    assert [call for call in calls if call[0] == "agent-input"] == [["agent-input", ""]]


@pytest.mark.parametrize("overrides", [
    {"AGENT_FAIL": "1"}, {"MISSING_OUTPUT": "1"}, {"FINDINGS": '{"findings": [{"file": 1}]}'},
])
def test_unsuccessful_review_does_not_silently_close(cli, tmp_path, overrides):
    result, _ = cli("review", "owner/repo", "42", "opencode", **overrides)
    assert result.returncode != 0
    assert "Press any key" in result.stderr
    assert (result.stdout + result.stderr).count("\a") == 1
    store = tmp_path / "reviews"
    assert len(list(store.glob("*.json"))) == 1, "the started review is kept so a rerun resumes it"
    assert bool(list(store.glob("*.findings.invalid"))) == ("FINDINGS" in overrides)
    assert not list(store.glob("*.findings"))
    for leftover in [*store.glob("*.packet.md"), *store.glob("*.progress")]:
        assert (store / (leftover.name.split(".")[0] + ".json")).exists(), f"orphan {leftover.name}"


def brief_field(brief, field):
    return next((line.removeprefix(f"{field}: ") for line in brief.splitlines() if line.startswith(f"{field}: ")), None)


def opencode_run(calls):
    args = next(args for name, *args in calls if name == "opencode")
    return args[args.index("--session") + 1], args[-1]


@pytest.mark.parametrize("again, resumes", [
    ({}, True),
    ({"PR_HEAD": "abcdef0123"}, False),
    ({"model": "claude-agent/opus#high"}, False),
    ({"finished": True}, False),
    ({"running": True}, False),
])
def test_rerunning_an_unfinished_review_of_the_same_head_resumes_its_session(cli, tmp_path, again, resumes):
    result, calls = cli("review", "owner/repo", "42", "opencode", MISSING_OUTPUT="1")
    assert result.returncode != 0
    session, brief = opencode_run(calls)
    out = brief_field(brief, "findings_file").removesuffix(".findings")
    if again.get("finished"):
        Path(f"{out}.md").write_text("# done\n")
    model = again.get("model", "openai/gpt-6.2-sol#high")
    env = {key: value for key, value in again.items() if key == "PR_HEAD"}
    with open(f"{out}.json", "r+") as held:
        if again.get("running"):
            fcntl.lockf(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        result, calls = cli("review", "owner/repo", "42", "opencode", model, input_text="r", **env)
    assert result.returncode == 0, result.stderr
    resumed_session, resumed_brief = opencode_run(calls)
    assert (resumed_session == session) == resumes
    assert (brief_field(resumed_brief, "findings_file") == f"{out}.findings") == resumes
    assert resumed_brief.startswith("This review was interrupted") == resumes
    assert brief_field(resumed_brief, "previous_findings") in (None, f"{out}.findings") and not (
        brief_field(resumed_brief, "previous_findings") and not again.get("finished")), "an unfinished review is no previous review"
    metas = list((tmp_path / "reviews").glob("*.json"))
    assert len(metas) == (1 if resumes else 2)


@pytest.mark.parametrize("anchor, valid", [("actual anchor", True), ("wrong anchor", False)])
def test_checked_out_review_validates_findings_against_the_pr_head(cli, tmp_path, anchor, valid):
    origin = tmp_path / "owner/repo"
    origin.mkdir(parents=True)

    def git(*args):
        return subprocess.check_output(["git", "-C", str(origin), *args], text=True).strip()

    git("init", "-q", "-b", "main")
    (origin / "a.txt").write_text("actual anchor\n")
    git("add", "a.txt")
    git("-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false",
        "-c", "core.hooksPath=/dev/null", "commit", "-qm", "fixture")
    head = git("rev-parse", "HEAD")
    git("update-ref", "refs/pull/42/head", head)
    clones = tmp_path / "clones"
    subprocess.run(["git", "clone", "-q", str(origin), str(clones / "repo")], check=True)
    findings = {"tldr": "Review", "findings": [{
        "file": "a.txt", "line": 1, "anchor": anchor, "category": "bug", "severity": "P1",
        "title": "Finding", "comment": "Comment.",
    }]}
    result, calls = cli("review", "owner/repo", "42", "opencode", input_text="\n",
                        REAL_GIT=shutil.which("git"), PR_HEAD=head, HOME=str(tmp_path),
                        FINDINGS=json.dumps(findings))
    assert "unrecognized arguments" not in result.stderr
    assert (result.returncode == 0) == valid, result.stderr
    assert any(name == "glow" for name, *_ in calls) == valid
    assert bool(list((tmp_path / "reviews").glob("*.findings.invalid"))) == (not valid)
    if not valid:
        assert "anchor does not match a.txt:1" in result.stdout


@pytest.mark.parametrize("earlier_pr, expected", [(42, True), (99, False)])
def test_review_brief_points_at_the_previous_review_of_the_same_pr(cli, tmp_path, earlier_pr, expected):
    store = tmp_path / "reviews"
    store.mkdir()
    base = store / f"20200101-000000__owner_repo__{earlier_pr}__codex"
    base.with_suffix(".json").write_text(json.dumps({
        "repo": "owner/repo", "pr": earlier_pr, "at": "earlier", "tool": "codex", "sha": "abc1234",
    }))
    base.with_suffix(".findings").write_text('{"tldr": "x", "findings": []}')
    base.with_suffix(".md").write_text("# earlier\n")
    result, calls = cli("review", "owner/repo", "42", "opencode")
    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == "opencode")[-1]
    assert (f"previous_findings: {base}.findings" in brief) == expected
    assert ("previous_sha: abc1234" in brief) == expected
    assert "check: ghd check " in brief


def background_review(calls):
    window = next(args for name, *args in calls if name == "tmux" and args[0] == "new-window")
    assert "-d" in window
    assert "GHD_BACKGROUND=1" in window, "esc in the review would not know it can go back to the inbox"
    options = {args[-2]: args[-1] for name, *args in calls if name == "tmux" and args[:3] == ["set-option", "-w", "-t"] and args[3] == "@7"}
    return shlex.split(window[-1]), options


@pytest.mark.parametrize("choice, review_args", [
    ({"action": "review", "model": "openai/gpt-6.2-sol#high"}, ["opencode", "openai/gpt-6.2-sol#high", "--instructions", "", "--again"]),
    ({"action": "review", "model": "claude-agent/opus#high", "instructions": "Only src/, it's #1\nskip $HOME"},
     ["opencode", "claude-agent/opus#high", "--instructions", "Only src/, it's #1\nskip $HOME", "--again"]),
])
def test_menu_starts_the_review_in_a_background_window(cli, choice, review_args):
    result, calls = cli("review", "owner/repo", "42", MENU_CHOICE=json.dumps(choice))
    assert result.returncode == 0, result.stderr
    command, options = background_review(calls)
    assert command[-2 - len(review_args):] == ["owner/repo", "42", *review_args]
    assert options["@ghd_review"] == "owner/repo#42"
    assert options["@ghd_model"] == choice["model"]
    assert not any(name == "tmux" and "new-pane" in args for name, *args in calls)


def saved_review(tmp_path, sha="1234567890"):
    store = tmp_path / "reviews"
    store.mkdir()
    saved = store / "20200101-000000__owner_repo__42__opencode"
    saved.with_suffix(".json").write_text(json.dumps({
        "repo": "owner/repo", "pr": 42, "at": "earlier", "tool": "opencode", "model": "m", "sha": sha}))
    saved.with_suffix(".md").write_text("# saved\n")
    saved.with_suffix(".findings").write_text('{"tldr": "x", "findings": []}')
    return saved


@pytest.mark.parametrize("choice, outcome", [("0", "opens"), ("1", "reviews"), ("", "cancels")])
def test_starting_a_review_of_an_already_reviewed_head_asks_first(cli, tmp_path, choice, outcome):
    saved = saved_review(tmp_path)
    result, calls = cli("review", "owner/repo", "42", "--start", "opencode", "m",
                        SCREEN_CHOICE=choice)
    assert result.returncode == 0, result.stderr
    request = next(args[0] for name, *args in calls if name == "screen-request")
    assert "1234567" in request["message"]
    started = any(name == "tmux" and args[0] == "new-window" for name, *args in calls)
    opened = [args for name, *args in calls if name == "tmux" and "new-pane" in args and ";" in args]
    assert started == (outcome == "reviews")
    assert bool(opened) == (outcome == "opens")
    if opened:
        assert floating_command(calls)[-3:] == ["owner/repo", "42", str(saved.with_suffix(".md"))]


def test_starting_a_review_of_a_new_head_asks_nothing(cli, tmp_path):
    saved_review(tmp_path, sha="older")
    result, calls = cli("review", "owner/repo", "42", "--start", "opencode", "m")
    assert result.returncode == 0, result.stderr
    assert not any(name == "screen-request" for name, *_ in calls)
    background_review(calls)


def test_starting_a_review_outside_tmux_runs_it_here(cli):
    result, calls = cli("review", "owner/repo", "42", "--start", "opencode", "claude-agent/opus#high", TMUX="")
    assert result.returncode == 0, result.stderr
    assert any(name == "opencode" for name, *_ in calls)


def test_review_again_skips_the_saved_review_question(cli, tmp_path):
    saved_review(tmp_path)
    result, calls = cli("review", "owner/repo", "42", "opencode", "--again", input_text="q")
    assert result.returncode == 0, result.stderr
    assert any(name == "opencode" for name, *_ in calls)


@pytest.mark.parametrize("background", ["", "1"])
def test_background_review_lets_escape_return_to_the_inbox_until_its_screen_starts(cli, background):
    result, calls = cli("review", "owner/repo", "42", "opencode", TMUX_PANE="%3", GHD_BACKGROUND=background)
    assert result.returncode == 0, result.stderr
    names = [name for name, *_ in calls]
    flags = [(i, args) for i, (name, *args) in enumerate(calls) if name == "tmux" and "@ghd_starting" in args]
    if not background:
        assert not flags
        return
    (set_at, set_args), (unset_at, unset_args) = flags
    assert set_args == ["set-option", "-p", "-t", "%3", "@ghd_starting", "1"]
    assert unset_args == ["set-option", "-p", "-u", "-t", "%3", "@ghd_starting"]
    assert set_at < unset_at < names.index("opencode")


def test_escape_is_bound_only_for_starting_reviews():
    conf = (ROOT / "ghd/tmux.conf").read_text()
    assert "bind -n Escape if -F '#{@ghd_starting}' 'last-window' 'send-keys Escape'" in conf


@pytest.mark.parametrize("fail, states", [("", ["working", "done"]), ("1", ["working", "error"])])
def test_review_reports_its_state_on_its_window(cli, fail, states):
    result, calls = cli("review", "owner/repo", "42", "opencode", TMUX_PANE="%3", AGENT_FAIL=fail)
    reported = [args[-1] for name, *args in calls if name == "tmux" and args[:4] == ["set-option", "-w", "-t", "%3"]]
    assert reported == states, calls


@pytest.mark.parametrize("tool", ["opencode"])
@pytest.mark.parametrize("instructions", ["", "Only review src/api.\nIgnore generated files."])
def test_review_instructions_reach_the_reviewer_and_the_saved_metadata(cli, tmp_path, tool, instructions):
    result, calls = cli("review", "owner/repo", "42", tool, "--instructions", instructions)
    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == tool)[-1]
    assert ("Instructions from the human" in brief) == bool(instructions)
    assert brief.endswith(instructions)
    meta = json.loads(next((tmp_path / "reviews").glob("*.json")).read_text())
    assert meta["instructions"] == instructions


@pytest.mark.parametrize("key, model", [("ctrl+g", "claude-agent/opus#high"), ("ctrl+t", "openai/gpt-6.2-sol#high")])
def test_review_shortcuts_start_in_the_background(cli, key, model):
    command = [arg.replace("{{.RepoName}}", "owner/repo").replace("{{.PrNumber}}", "42")
               for arg in key_command(key)]
    assert "run-shell" not in command, "tmux run-shell would expand the model's #high as a format"
    result, calls = cli(*command[1:])
    assert result.returncode == 0, result.stderr
    review, _ = background_review(calls)
    assert review[-7:] == ["owner/repo", "42", "opencode", model, "--instructions", "", "--again"]
    assert not any(name == "osascript" for name, *_ in calls)


def test_review_uses_a_popup_on_older_tmux(cli):
    result, calls = cli("open", "floating", "ghd", "review", "owner/repo", "42", "opencode", TMUX_LEGACY="1")
    assert result.returncode == 0, result.stderr
    popup = next(args for name, *args in calls if name == "tmux" and args[0] == "display-popup")
    assert shlex.split(popup[-1])[-5:] == ["ghd", "review", "owner/repo", "42", "opencode"]


@pytest.mark.parametrize("tool", ["opencode"])
def test_completed_review_opens_its_saved_markdown_before_returning(cli, tool):
    result, calls = cli("review", "owner/repo", "42", tool, input_text="\n")
    assert result.returncode == 0, result.stderr
    agent = next(args for name, *args in calls if name == tool)
    markdown = next(line.removeprefix("review_file: ") for line in agent[-1].splitlines()
                    if line.startswith("review_file: "))
    viewers = [args for name, *args in calls if name == "glow"]
    assert len(viewers) == 1, calls
    assert "-p" in viewers[0] and viewers[0][-1] == markdown
    assert result.stdout.count("\a") == 1


def test_popup_can_open_a_ghostty_tab_with_literal_arguments(cli):
    result, calls = cli("open", "popup", str(ROOT / "ghd/open"), "tab", "printf", "hello 'world' $HOME", RUN_POPUP="1")
    assert result.returncode == 0, result.stderr
    surfaces = [args for name, *args in calls if name == "osascript"]
    assert len(surfaces) == 1, calls
    assert shlex.split(surfaces[0][2]) == ["printf", "hello 'world' $HOME"]


def test_open_window_uses_rex_when_term_program_is_rex(cli):
    result, calls = cli("open", "window", "claude", "/visual-review 42", TERM_PROGRAM="rex")
    assert result.returncode == 0, result.stderr
    surfaces = [args for name, *args in calls if name == "osascript"]
    assert len(surfaces) == 1, calls
    assert surfaces[0][1] == "window"
    assert shlex.split(surfaces[0][2]) == ["claude", "/visual-review 42"]


@pytest.mark.parametrize("action, script", [("past", "history.py"), ("post", "post.py")])
def test_menu_opens_the_selected_picker_in_a_larger_popup(cli, action, script):
    result, calls = cli("review", "owner/repo", "42", MENU_CHOICE=json.dumps({"action": action}))
    assert result.returncode == 0, result.stderr
    popups = [args for name, *args in calls if name == "tmux" and args[0] == "display-popup"]
    assert len(popups) == 2
    assert popups[-1][popups[-1].index("-w") + 1] == "90%"
    assert shlex.split(popups[-1][-1])[-3:] == [str(ROOT / "ghd" / script), "owner/repo", "42"]


@pytest.mark.parametrize("model, overrides, middle, weak", [
    ("openai/gpt-6.2-sol#high", {}, "openai/gpt-6.1-terra#high", "openai/gpt-6-luna"),
    ("openai/gpt-6.2-sol-fast#high", {}, "openai/gpt-6.1-terra-fast#high", "openai/gpt-6-luna-fast"),
    ("claude-agent/opus#high", {}, "claude-agent/sonnet#high", "claude-agent/haiku"),
    ("openai/gpt-6.2-sol#high", {"GHD_VERIFY_MODEL": "claude-agent/haiku", "GHD_MIDDLE_MODEL": "claude-agent/sonnet"},
     "claude-agent/sonnet", "claude-agent/haiku"),
    ("vercel/alibaba/qwen3.8-max", {}, "vercel/alibaba/qwen3.8-max", "vercel/alibaba/qwen3.8-max"),
])
def test_review_configures_middle_and_verification_models(cli, tmp_path, model, overrides, middle, weak):
    result, calls = cli("review", "owner/repo", "42", "opencode", model, **overrides)
    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == "opencode")[-1]
    assert f"middle_model: {middle}" in brief and f"verification_model: {weak}" in brief
    meta = json.loads(next((tmp_path / "reviews").glob("*.json")).read_text())
    assert (meta["middle_model"], meta["verification_model"]) == (middle, weak)


@pytest.mark.parametrize("model, models, message", [
    ("claude-agent/opus#high", "openai/gpt-6.2-sol\nopenai/gpt-6.1-terra\nopenai/gpt-6-luna",
     "OpenCode has no claude-agent models. Log in with: opencode auth login claude-agent"),
    ("openai/gpt-6.2-sol#high", "claude-agent/opus\nclaude-agent/sonnet\nclaude-agent/haiku",
     "OpenCode has no openai models. Log in with: opencode auth login openai"),
    ("openai/gpt-6.2-sol#high", "openai/gpt-6.2-sol\nopenai/gpt-6-luna",
     "openai/gpt-6.1-terra#high is not in `opencode models`."),
])
def test_review_stops_before_fetching_when_opencode_lacks_a_model(cli, model, models, message):
    result, calls = cli("review", "owner/repo", "42", "opencode", model, MODELS=models)
    assert result.returncode == 1
    assert message in result.stderr
    assert not any(name in ("git", "opencode") for name, *_ in calls), calls


def test_review_brief_and_metadata_name_the_packet_mode(cli, tmp_path):
    result, calls = cli("review", "owner/repo", "42", "opencode")
    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == "opencode")[-1]
    packet = Path(next(line.removeprefix("packet: ") for line in brief.splitlines() if line.startswith("packet: ")))
    context = int(next(line.removeprefix("packet_context_lines: ") for line in brief.splitlines()
                       if line.startswith("packet_context_lines: ")))
    assert packet.read_text().splitlines()[context] == "## Diff"
    assert "mode: single" in brief
    assert json.loads(next((tmp_path / "reviews").glob("*.json")).read_text())["mode"] == "single"


@pytest.mark.parametrize("key, opens_saved, reviews", [("\n", True, False), ("o", True, False), ("r", False, True), ("q", False, False)])
def test_review_of_an_already_reviewed_head_offers_the_saved_review(cli, tmp_path, key, opens_saved, reviews):
    store = tmp_path / "reviews"
    store.mkdir()
    saved = store / "20200101-000000__owner_repo__42__opencode"
    saved.with_suffix(".json").write_text(json.dumps({
        "repo": "owner/repo", "pr": 42, "at": "earlier", "tool": "opencode", "model": "m", "sha": "1234567890"}))
    saved.with_suffix(".md").write_text("# saved\n")
    saved.with_suffix(".findings").write_text('{"tldr": "x", "findings": []}')
    result, calls = cli("review", "owner/repo", "42", "opencode", input_text=key)
    assert result.returncode == 0, result.stderr
    assert any(name == "opencode" for name, *_ in calls) == reviews
    viewed = [args[-1] for name, *args in calls if name == "glow"]
    assert (viewed == [str(saved.with_suffix(".md"))]) == opens_saved


def checked_out_pr(tmp_path, commits: int, *, publish_pull_ref=True):
    origin = tmp_path / "owner/repo"
    origin.mkdir(parents=True)

    def git(*args):
        return subprocess.check_output(["git", "-C", str(origin), *args], text=True).strip()

    def commit(content, message):
        (origin / "a.txt").write_text(content)
        git("add", "a.txt")
        git("-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false",
            "-c", "core.hooksPath=/dev/null", "commit", "-qm", message)
        return git("rev-parse", "HEAD")

    git("init", "-q", "-b", "main")
    base = commit("base\n", "base")
    git("checkout", "-qb", "feature")
    shas = [commit("line\n" * (n + 1) * 150, f"commit {n}") for n in range(commits)]
    git("checkout", "-q", "main")
    if publish_pull_ref:
        git("update-ref", "refs/pull/42/head", shas[-1])
    subprocess.run(["git", "clone", "-q", "--no-local", "--single-branch", str(origin),
                    str(tmp_path / "clones/repo")], check=True)
    return [base, *shas]


def test_review_checks_out_the_head_when_the_pull_ref_is_missing(cli, tmp_path):
    base, head = checked_out_pr(tmp_path, 1, publish_pull_ref=False)
    result, calls = cli("review", "owner/repo", "42", "opencode", input_text="\n",
                        REAL_GIT=shutil.which("git"), PR_HEAD=head, HOME=str(tmp_path))

    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == "opencode")[-1]
    assert f"head: {head}\n" in brief
    assert f"merge_base: {base}\n" in brief


def test_reviews_of_same_pr_started_in_same_second_use_separate_files_and_worktrees(cli, tmp_path):
    _, head = checked_out_pr(tmp_path, 1)
    date = tmp_path / "date"
    date.write_text("#!/bin/sh\nprintf '20261124-120000\\n'\n")
    date.chmod(0o755)
    worktrees = []
    for _ in range(2):
        result, calls = cli("review", "owner/repo", "42", "opencode", input_text="r",
                            REAL_GIT=shutil.which("git"), PR_HEAD=head, HOME=str(tmp_path))
        assert result.returncode == 0, result.stderr
        for command, *args in calls:
            if command == "git" and "add" in args and "worktree" in args:
                worktrees.append(Path(args[-2]))

    assert len(list((tmp_path / "reviews").glob("*.findings"))) == 2
    assert len(set(worktrees)) == 2
    assert all(not path.exists() for path in worktrees)


@pytest.mark.parametrize("previous_known, mode", [(True, "single"), (False, "specialists")])
def test_rereview_reads_the_delta_from_the_existing_clone(cli, tmp_path, previous_known, mode):
    base, _, first, head = checked_out_pr(tmp_path, 3)
    store = tmp_path / "reviews"
    store.mkdir()
    previous = store / "20200101-000000__owner_repo__42__opencode"
    previous.with_suffix(".json").write_text(json.dumps({
        "repo": "owner/repo", "pr": 42, "at": "earlier", "tool": "opencode", "merge_base": base,
        "sha": first if previous_known else "f" * 40}))
    previous.with_suffix(".findings").write_text('{"tldr": "x", "findings": []}')
    previous.with_suffix(".md").write_text("# earlier\n")
    result, calls = cli("review", "owner/repo", "42", "opencode", input_text="\n",
                        REAL_GIT=shutil.which("git"), PR_HEAD=head, HOME=str(tmp_path))
    assert result.returncode == 0, result.stderr
    brief = next(args for name, *args in calls if name == "opencode")[-1]
    packet = Path(next(line.removeprefix("packet: ") for line in brief.splitlines() if line.startswith("packet: "))).read_text()
    assert (f"previous: {first}" in packet) == previous_known
    assert (f"changes ({base}..{first}) replayed onto the current merge base" in packet) == previous_known
    assert f"mode: {mode}" in brief


@pytest.mark.parametrize("tool", ["pi", "claude", "unknown"])
def test_review_rejects_other_harnesses_before_fetching(cli, tool):
    result, calls = cli("review", "owner/repo", "42", tool)
    assert result.returncode == 1
    assert "OpenCode" in result.stderr
    assert not any(name == "gh" for name, *_ in calls)
