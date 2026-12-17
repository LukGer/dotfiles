import json

import pytest

import pictures
import verify


def flag(**fields):
    return {"flag": "1", "file": "", "line": 0, "screen": "Users", "comment": "The button is cut off.", "decision": "keep", **fields}


@pytest.mark.parametrize("fields, expected", [
    ({}, True),
    ({"decision": None}, True),
    ({"flag": None}, False),
    ({"decision": "skip"}, False),
    ({"decision": "posted"}, False),
    ({"verification": [{"verdict": "uncertain"}]}, False),
])
def test_only_open_unchecked_flags_wait(fields, expected):
    assert bool(verify.waiting([flag(**fields)])) == expected


@pytest.mark.parametrize("reply", [
    '{"verdicts": [{"index": 1, "verdict": "confirmed"}, {"index": 2, "verdict": "maybe"}]}',
    'Here:\n```json\n{"verdicts": [{"index": 1, "verdict": "confirmed"}]}\n```',
])
def test_verdicts_are_read_from_the_reply(reply):
    assert verify.verdicts(reply) == [{"index": 1, "verdict": "confirmed"}]


def test_a_reply_without_verdicts_is_an_error():
    with pytest.raises(ValueError):
        verify.verdicts("I could not check this.")


@pytest.mark.parametrize("flagged, answer, expected", [
    (flag(), {"verdict": "confirmed", "file": "a.css", "line": 3}, {"file": "a.css", "line": 3, "anchor": "a.css:3", "decision": "keep"}),
    (flag(), {"verdict": "confirmed", "file": "gone.css", "line": 3}, {"file": "", "line": 0, "decision": "keep"}),
    (flag(), {"verdict": "uncertain"}, {"file": "", "decision": "keep"}),
    (flag(), {"verdict": "refuted"}, {"decision": None}),
    (flag(file="b.ts", line=9, anchor="mine"), {"verdict": "confirmed", "file": "a.css", "line": 3}, {"file": "b.ts", "line": 9, "anchor": "mine"}),
])
def test_an_answer_lands_on_its_flag(flagged, answer, expected):
    agents = {"file": "x", "line": 1, "comment": "not a flag"}
    findings = [agents, flagged]
    text_of = lambda file, line: None if file == "gone.css" else f"{file}:{line}"
    assert verify.record(findings, [dict(flagged)], [{"index": 1, "reason": "why", **answer}], "m", text_of) == 1
    assert {key: flagged.get(key) for key in expected} == expected
    assert flagged["verification"] == [{"model": "m", "verdict": answer["verdict"], "reason": "why"}]
    assert "verification" not in agents


@pytest.mark.parametrize("index, findings", [(0, [flag()]), (2, [flag()]), (1, [])])
def test_answers_without_a_flag_are_ignored(index, findings):
    assert verify.record(findings, [flag()], [{"index": index, "verdict": "confirmed"}], "m", lambda *_: None) == 0


def test_the_prompt_names_lines_and_screens():
    text = verify.prompt([flag(file="a.ts", line=4), flag(pictures=[{"label": "After", "file": "/x"}])])
    assert "1. On a.ts:4: The button is cut off." in text
    assert "2. On the screen “Users”" in text and "finding-2-after" in text


@pytest.mark.parametrize("data, expected", [(b"\x89PNG\r\n", "png"), (b"\xff\xd8\xff\xe0", "jpeg"), (b"RIFF0000WEBP", "webp")])
def test_pictures_are_named_by_their_content(data, expected):
    assert pictures.extension(data) == expected


def test_only_hosted_pictures_are_shown():
    shown = pictures.markdown([{"label": "Before", "url": "https://b"}, {"label": "After", "file": "/a"}])
    assert shown == "| Before |\n| --- |\n| ![Before](https://b) |"
