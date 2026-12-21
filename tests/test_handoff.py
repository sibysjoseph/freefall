"""Building work and "Claude, ..." go to Claude Code on a client that can
start it (capability `handoff`, the Windows listener): the brain sends the
words in a `handoff` event and plans nothing, so no frame reaches a model."""

import asyncio
import json

import pytest
from jsonschema import Draft202012Validator

from freefall import handoff
from freefall.config import Config
from freefall.server.session import Session
from brain_host import as_brain_host
from test_protocol_spec import SPEC, FakeWS

VALIDATOR = Draft202012Validator(SPEC)


@pytest.mark.parametrize(
    "said, words",
    [
        ("Claude, make a short video about my trip to Goa", "make a short video about my trip to Goa"),
        ("Hey Claude, can you fix the build", "fix the build"),
        ("ask Claude to write a script that renames my photos", "write a script that renames my photos"),
        ("Claude Code: add captions to the fireplace video", "add captions to the fireplace video"),
        ("cloud code, refactor the tools folder", "refactor the tools folder"),
        ("tell Claude to edit the fireplace video", "edit the fireplace video"),
        ("Clawed, render the reel again", "render the reel again"),
    ],
)
def test_named_requests_go_with_the_name_taken_off(said, words):
    assert handoff.route(said) == words
    assert handoff.route(said, auto=False) == words


@pytest.mark.parametrize(
    "said",
    [
        "make a 30 second video about the fireplace with calm music",
        "Create a YouTube short from the beach clips",
        "build me a website for my bakery",
        "write a Python script that sorts my downloads",
        "can you make an app that tracks my water intake",
        "I want you to generate subtitles for the interview",
        "make a slideshow of the photos in my trip folder",
    ],
)
def test_building_work_goes_when_automatic(said):
    assert handoff.route(said) == said
    assert handoff.route(said, auto=False) is None


@pytest.mark.parametrize(
    "said",
    [
        "open notepad",
        "make this video full screen",
        "make that window bigger",
        "create a new folder on the desktop",
        "write an email to John",
        "click the play button on the video",
        "scroll down",
        "play the next video",
        "Freefall, make a video call to mom",
        "Freefall, build a website",
        "the cloud is slow today",
        "Claude",
    ],
)
def test_screen_work_stays_with_freefall(said):
    assert handoff.route(said) is None


def _run(capabilities, text, **cfg):
    async def go():
        ws = FakeWS()
        s = Session(Config(provider="fake:demo", decider="fake", stt="fake:search", **cfg), ws)
        await s.create({"modes": ["dry-run"], "capabilities": capabilities, "platform": "windows"})
        described = await s.start(text, user=True)
        planned = s.job is not None
        if s.job:
            s.job.cancel()
        await s.close()
        return ws.text, described, planned

    return asyncio.run(go())


def test_the_brain_hands_off_without_planning_and_the_events_validate():
    frames, described, planned = _run(["handoff"], "Claude, make a video about the fireplace")
    handed = [f for f in frames if f["type"] == "handoff"]
    assert [h["data"] for h in handed] == [
        {"task_id": described["task_id"], "to": "claude-code", "text": "make a video about the fireplace"}
    ]
    assert not planned, "nothing is planned, no frame goes to a model"
    assert described["state"] == "done" and described["origin"] == "user"
    updates = [f["data"] for f in frames if f["type"] == "task.updated"]
    assert updates and updates[-1]["state"] == "done"
    assert updates[-1]["title"] == "Claude, make a video about the fireplace"
    kinds = [f["type"] for f in frames]
    assert kinds.index("handoff") < max(i for i, k in enumerate(kinds) if k == "task.updated"), kinds
    bad = [(f["type"], list(VALIDATOR.iter_errors(f))) for f in frames if list(VALIDATOR.iter_errors(f))]
    assert not bad, bad


def test_without_the_capability_or_with_auto_off_it_is_planned_as_before(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    frames, _, planned = _run([], "Claude, make a video about the fireplace")
    assert not [f for f in frames if f["type"] == "handoff"] and planned
    frames, _, planned = _run(["handoff"], "make a video about the fireplace", handoff_auto=False)
    assert not [f for f in frames if f["type"] == "handoff"] and planned
    frames, _, _ = _run(["handoff"], "Claude, make a video about the fireplace", handoff_auto=False)
    assert [f for f in frames if f["type"] == "handoff"], "naming Claude always hands off"


def test_the_handoff_event_is_in_the_spec():
    assert "handoff" in SPEC["x-capabilities"]
    d = SPEC["$defs"]["Handoff"]
    assert d["x-events"] == ["handoff"] and d["x-direction"] == "brain-to-client"
    assert json.dumps(d["examples"][0])
