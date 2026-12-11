import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import lyrics_tool as lt  # noqa: E402


def track(**overrides):
    values = {
        "path": Path("/music/Artist/Album/Title.flac"),
        "rel": "Artist/Album/Title.flac",
        "artist": "Stahlmann",
        "title": "Schwarz",
        "album": "Adamant",
        "duration": 190.0,
    }
    values.update(overrides)
    return lt.Track(**values)


class TextTests(unittest.TestCase):
    def test_normalize_ignores_case_accents_and_punctuation(self):
        self.assertEqual(lt.normalize("Böse Mädchen!"), "bose madchen")
        self.assertEqual(lt.normalize("TILL LINDEMANN"), "till lindemann")

    def test_similarity_handles_feat_and_punctuation(self):
        self.assertGreater(lt.similarity("I Won't Wake Up", "I Wont Wake Up"), 0.9)
        self.assertGreater(lt.similarity("Song (Remastered)", "Song"), 0.9)

    def test_lrc_detection_and_stripping(self):
        text = "[ar:Artist]\n[00:01.00] First line\n[00:05.24] Second line\n"
        self.assertTrue(lt.is_lrc(text))
        self.assertEqual(lt.strip_lrc(text), "First line\nSecond line")

    def test_plain_text_is_not_lrc(self):
        text = "First line\nSecond line\n"
        self.assertFalse(lt.is_lrc(text))

    def test_usable_rejects_empty_short_and_single_line(self):
        self.assertFalse(lt.usable(""))
        self.assertFalse(lt.usable("short"))
        self.assertFalse(lt.usable("only one long enough line here yeah"))


class ScoreTests(unittest.TestCase):
    def test_exact_candidate_scores_high(self):
        candidate = {
            "trackName": "Schwarz",
            "artistName": "Stahlmann",
            "albumName": "Adamant",
            "duration": 190.0,
        }
        self.assertGreater(lt.combined_score(track(), candidate), 0.95)

    def test_wrong_artist_is_rejected(self):
        candidate = {
            "trackName": "Schwarz",
            "artistName": "Someone Else",
            "albumName": "Adamant",
            "duration": 190.0,
        }
        self.assertEqual(lt.combined_score(track(), candidate), 0.0)

    def test_duration_drift_reduces_score(self):
        base = {
            "trackName": "Schwarz",
            "artistName": "Stahlmann",
            "albumName": "Adamant",
            "duration": 190.0,
        }
        drift = dict(base, duration=215.0)
        self.assertLess(lt.combined_score(track(), drift), lt.combined_score(track(), base))
        self.assertLess(lt.combined_score(track(), dict(base, duration=260.0)), 0.8)

    def test_instrumental_is_penalized(self):
        candidate = {
            "trackName": "Schwarz",
            "artistName": "Stahlmann",
            "albumName": "Adamant",
            "duration": 190.0,
        }
        self.assertLess(
            lt.combined_score(track(), dict(candidate, instrumental=True)),
            lt.combined_score(track(), candidate),
        )


class FallbackTests(unittest.TestCase):
    def run_fetch(self, providers):
        with mock.patch.dict(lt.PROVIDERS, providers, clear=True), mock.patch.object(
            lt.time, "sleep", lambda _seconds: None
        ):
            return lt.fetch_best(track())

    def test_synced_online_beats_plain_embedded(self):
        result = self.run_fetch(
            {
                "sidecar": lambda _t: None,
                "embedded": lambda _t: lt.Lyrics("embedded", "plain line\nsecond line", False),
                "lrclib": lambda _t: lt.Lyrics("lrclib", "[00:01.00] hi\n[00:02.00] there", True),
                "lyricsovh": lambda _t: None,
            }
        )
        self.assertIsNotNone(result)
        self.assertEqual(result.provider, "lrclib")
        self.assertTrue(result.synced)

    def test_synced_embedded_beats_synced_online(self):
        result = self.run_fetch(
            {
                "sidecar": lambda _t: None,
                "embedded": lambda _t: lt.Lyrics("embedded", "[00:01.00] a\n[00:02.00] b", True),
                "lrclib": lambda _t: lt.Lyrics("lrclib", "[00:01.00] a\n[00:02.00] b", True),
                "lyricsovh": lambda _t: None,
            }
        )
        self.assertEqual(result.provider, "embedded")

    def test_plain_local_beats_plain_online(self):
        result = self.run_fetch(
            {
                "sidecar": lambda _t: None,
                "embedded": lambda _t: lt.Lyrics("embedded", "local line\nsecond line", False),
                "lrclib": lambda _t: lt.Lyrics("lrclib", "online line\nsecond line", False),
                "lyricsovh": lambda _t: None,
            }
        )
        self.assertEqual(result.provider, "embedded")

    def test_lyricsovh_is_last_resort(self):
        result = self.run_fetch(
            {
                "sidecar": lambda _t: None,
                "embedded": lambda _t: None,
                "lrclib": lambda _t: None,
                "lyricsovh": lambda _t: lt.Lyrics("lyricsovh", "a line\nb line", False),
            }
        )
        self.assertEqual(result.provider, "lyricsovh")


if __name__ == "__main__":
    unittest.main()
