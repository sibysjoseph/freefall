"""stt_words: names the speaker may say, sent to speech-to-text as a spelling hint."""

from freefall.audio.stt import MAX_WORD_CHARS, MAX_WORDS, make_stt, parse_words
from freefall.config import Config


def test_words_are_cleaned_and_capped():
    assert parse_words(" ynoTV, , ynoTV ,Jurassic  Park") == ["ynoTV", "Jurassic Park"]
    assert parse_words('say "x"\n') == ["say x"]  # no quotes or control characters
    assert parse_words("") == []
    assert len(parse_words(",".join(f"w{i}" for i in range(99)))) == MAX_WORDS
    assert len(parse_words("a" * 99)[0]) == MAX_WORD_CHARS


def test_gemini_names_the_words_and_the_language():
    stt = make_stt("gemini:gemini-3.5-flash-lite", Config(stt_language="en", stt_words="ynoTV"))
    assert stt.prompt.startswith(
        'The speaker uses English. Names the speaker may say, spelled exactly like this: "ynoTV". '
    )
    assert stt.prompt.endswith("an empty string if there is no speech.")
    plain = make_stt("gemini:gemini-3.5-flash-lite", Config())
    assert "Names" not in plain.prompt and "speaker uses" not in plain.prompt


def test_openai_sends_the_words_as_its_prompt():
    stt = make_stt("openai:gpt-4o-mini-transcribe", Config(stt_words="ynoTV, Wynk"))
    assert stt.form()["prompt"] == "ynoTV, Wynk"
    assert "prompt" not in make_stt("openai:gpt-4o-mini-transcribe", Config()).form()


def test_the_environment_sets_the_words(monkeypatch, tmp_path):
    from freefall.config import load_config

    monkeypatch.setenv("FREEFALL_STT_WORDS", "ynoTV")
    monkeypatch.setenv("FREEFALL_STT_LANGUAGE", "en")
    empty = tmp_path / "freefall.toml"
    empty.write_text("")
    cfg = load_config(empty)
    assert (cfg.stt_words, cfg.stt_language) == ("ynoTV", "en")
