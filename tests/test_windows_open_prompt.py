"""A Windows client that opens apps itself (capability `open`) gets
`open "Name"` in the planner prompt instead of the Start menu: through Start,
the next `type` landed in the search box while Notepad was still starting
(the voice task "open notepad and say it is working")."""

from freefall.brain.prompt import system_prompt


def _prompt(**kw):
    return system_prompt("pixels", platform="windows", app_client=True, **kw)


def test_a_windows_client_that_opens_apps_is_told_to_use_open():
    p = _prompt(client_opens=True)
    assert 'open "Name"' in p and 'open "Notepad"' in p
    assert "Never use the Start menu or the win key for that" in p
    assert "Press win to open Start" not in p


def test_without_the_capability_the_prompt_is_unchanged():
    assert _prompt() == _prompt(client_opens=False)
    assert "Press win to open Start" in _prompt()
    assert 'open "Name"' not in _prompt()


def test_guide_and_other_platforms_ignore_it():
    assert 'open "Name"' not in system_prompt("pixels", platform="windows", app_client=True, client_opens=True, guide=True)
    linux = system_prompt("pixels", platform="linux", app_client=True, client_opens=True)
    assert linux == system_prompt("pixels", platform="linux", app_client=True)
