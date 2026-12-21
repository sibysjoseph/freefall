"""Spoken requests that go to Claude Code instead of the screen agent.

A client with capability `handoff` (the Windows listener) can start Claude
Code on the user's PC. For a spoken or typed user task that is building
work (a video, an app, a script, code), the brain sends the user's words to
that client (`handoff` event) and plans nothing: no screenshot goes to the
planner, nothing is clicked. The client starts Claude Code in a window of
its own, with the words as the first prompt.

Two ways in, both decided here from the words alone (no model call):

- Named: the request starts with Claude ("Claude, make ...", "ask Claude
  to ...", "Claude Code ..."), including what speech-to-text often writes
  for it ("Cloud code", "Clawed").
- Building work, when automatic handoff is on: a making verb with a thing
  Claude Code builds ("make a 30 second video about ...", "build a website
  for ...", "write a Python script that ..."). Requests about what is on
  screen ("edit this video", "make that window bigger") stay with Freefall,
  and "Freefall, ..." always does.
"""

from __future__ import annotations

import re

# "hey", "ok", "please" before the name.
_LEAD = r"(?:(?:hey|hi|ok|okay|please|so|and)[\s,]+)*"
# Claude and what speech-to-text writes for it. "cloud" only with "code"
# or after ask/tell (plain "cloud ..." is a word of its own).
_NAME = r"(?:claude|claud|clawed|klod|clod)(?:[\s-]+code)?|cloud[\s-]+code"
_ASK = r"(?:ask|tell|have|get|use|let)\s+(?:(?:claude|claud|clawed|cloud)(?:[\s-]+code)?)"
_NAMED = re.compile(
    rf"^\s*{_LEAD}(?:(?P<ask>{_ASK})|(?P<name>{_NAME}))\b[\s,:;.!-]*(?:(?:to|please|can\s+you|could\s+you|would\s+you)\b[\s,]*)*(?P<rest>.*)$",
    re.IGNORECASE | re.DOTALL,
)
_FREEFALL = re.compile(rf"^\s*{_LEAD}free[\s-]?fall\b", re.IGNORECASE)

_VERBS = (
    r"make|build|create|generate|produce|render|write|code|program|develop|design|animate|compose|draft|scaffold"
    r"|set\s+up|put\s+together|whip\s+up"
)
_THINGS = (
    r"videos?|reels?|shorts?|youtube\s+shorts?|tik\s*toks?|clips?|montages?|animations?|trailers?|intros?|outros?"
    r"|slideshows?|vlogs?|music\s+videos?|lyric\s+videos?|explainers?|subtitles?|captions?|voice\s*overs?"
    r"|apps?|applications?|websites?|web\s*sites?|web\s*pages?|landing\s+pages?|sites?|web\s+apps?"
    r"|scripts?|programs?|code|functions?|games?|tools?|bots?|extensions?|plugins?|plug-ins?|apis?|dashboards?"
    r"|remotion|python|javascript|typescript|powershell|html|css|react|components?|repos?|repositor(?:y|ies)"
    r"|skills?|automations?|pipelines?|mcp\s+servers?"
)
# A making verb, then (within a few words) a thing Claude Code makes.
_BUILD = re.compile(
    rf"^\s*{_LEAD}(?:(?:can|could|would|will)\s+you\s+|i\s+(?:want|need)\s+(?:you\s+)?to\s+|let'?s\s+|go\s+)?"
    rf"(?:{_VERBS})\b(?:\s+(?:me|us))?(?:\s+\S+){{0,6}}?\s+(?:{_THINGS})\b",
    re.IGNORECASE,
)
# The words point at the screen: Freefall's job, not Claude Code's.
_ON_SCREEN = re.compile(
    r"\b(?:this|that|these|those|here|there|it)\b(?!\s+(?:is|was|says|shows|explains|about|of|for|on|with|in)\b)"
    r"|\bon\s+(?:the\s+|my\s+)?screen\b|\bin\s+front\b|\bthe\s+(?:open|current|active)\s+(?:window|app|tab)\b"
    r"|\b(?:click|press|scroll|open|close|minimi[sz]e|maximi[sz]e|switch\s+to|go\s+to|type)\b",
    re.IGNORECASE,
)

# Claude Code's name in the event; one target so far.
CLAUDE_CODE = "claude-code"


def named(text: str) -> str | None:
    """The request after "Claude, ..." / "ask Claude to ...", or None."""
    if _FREEFALL.match(text):
        return None
    m = _NAMED.match(text)
    if not m:
        return None
    rest = m.group("rest").strip(" \t\r\n,:;.-")
    return rest or None


def building(text: str) -> bool:
    """A request to make something Claude Code builds, and not about the screen."""
    if _FREEFALL.match(text):
        return False
    m = _BUILD.match(text)
    if not m:
        return False
    return not _ON_SCREEN.search(m.group(0))


def route(text: str, auto: bool = True) -> str | None:
    """The words to hand to Claude Code, or None to plan the task as usual.
    `auto`: building work goes too, not only requests that name Claude."""
    request = named(text)
    if request is not None:
        return request
    if auto and building(text):
        return text.strip()
    return None
