#!/usr/bin/env python3
"""Local lyrics pilot for Sonzeer.

This is intentionally a standalone script: it does not touch the server or
client source. It reads a music directory, matches each track against a few
free lyric providers, and can write LRC/TXT sidecars to a separate output
directory.

Providers, in the order used by `fetch`:

  1. embedded  - lyrics already stored in the file tags (LYRICS/USLT/...)
  2. sidecar   - an existing .lrc/.txt next to the audio file
  3. lrclib    - https://lrclib.net (plain + synced LRC, no API key)
  4. lyricsovh - https://lyrics.ovh (plain only, no API key)

Examples:

  # Show what is already available per provider
  scripts/lyrics/lyrics_tool.py probe --library ~/Music

  # Fetch the best lyrics into a mirror directory (never modifies the library)
  scripts/lyrics/lyrics_tool.py fetch --library ~/Music --out /tmp/lyrics

  # Same, but write .lrc/.txt next to the audio files
  scripts/lyrics/lyrics_tool.py fetch --library ~/Music --in-place

  # Inspect one file
  scripts/lyrics/lyrics_tool.py show --library ~/Music --track "Stahlmann - Schwarz"
"""

from __future__ import annotations

import argparse
import difflib
import json
import re
import subprocess
import sys
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable

AUDIO_EXTENSIONS = {".flac", ".mp3", ".m4a", ".opus", ".ogg", ".wav"}
USER_AGENT = "sonzeer-lyrics-probe/0.1 (+https://github.com/Nicoolodion/sonzeer)"
HTTP_TIMEOUT = 15.0
LRCLIB_DELAY = 0.45
MIN_TITLE_SCORE = 0.74
MIN_ARTIST_SCORE = 0.58
MIN_COMBINED_SCORE = 0.76

LRC_TIMESTAMP = re.compile(r"\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]")
LRC_META = re.compile(r"^\[(ar|al|ti|by|offset|re|ve|length):", re.IGNORECASE)


@dataclass
class Track:
    path: Path
    rel: str
    artist: str = ""
    title: str = ""
    album: str = ""
    duration: float | None = None
    isrc: str = ""

    @property
    def key(self) -> str:
        return f"{self.artist} - {self.title}"


@dataclass
class Lyrics:
    provider: str
    text: str
    synced: bool
    score: float = 1.0
    matched_artist: str = ""
    matched_title: str = ""
    matched_album: str = ""
    matched_duration: float | None = None
    url: str = ""
    instrumental: bool = False
    note: str = ""

    def to_dict(self) -> dict:
        return {
            "provider": self.provider,
            "synced": self.synced,
            "score": round(self.score, 3),
            "chars": len(self.text),
            "lines": count_lyric_lines(self.text),
            "matched_artist": self.matched_artist,
            "matched_title": self.matched_title,
            "matched_album": self.matched_album,
            "matched_duration": self.matched_duration,
            "url": self.url,
            "instrumental": self.instrumental,
            "note": self.note,
        }


# ---------------------------------------------------------------------------
# Text helpers


def normalize(value: str) -> str:
    """Case/accent/punctuation-insensitive form used for fuzzy matching."""
    value = unicodedata.normalize("NFKD", value or "")
    value = "".join(ch for ch in value if not unicodedata.combining(ch))
    value = value.casefold()
    value = re.sub(r"\([^)]*\)|\[[^\]]*\]", " ", value)
    value = re.sub(r"\b(feat|ft|featuring)\.?\s+.*$", " ", value)
    value = re.sub(r"[^a-z0-9]+", " ", value)
    return " ".join(value.split())


def similarity(a: str, b: str) -> float:
    a, b = normalize(a), normalize(b)
    if not a or not b:
        return 0.0
    if a == b:
        return 1.0
    # Token-set similarity handles "Artist feat. X" and punctuation noise.
    ta, tb = set(a.split()), set(b.split())
    token_score = len(ta & tb) / max(1, len(ta | tb))
    sequence = difflib.SequenceMatcher(None, a, b).ratio()
    return max(sequence, token_score)


def duration_score(expected: float | None, actual: float | None) -> float:
    if expected is None or actual is None or expected <= 0 or actual <= 0:
        return 0.5
    diff = abs(expected - actual)
    if diff <= 2:
        return 1.0
    if diff >= 20:
        return 0.0
    return max(0.0, 1.0 - (diff - 2) / 18)


def combined_score(track: Track, candidate: dict) -> float:
    title = similarity(track.title, candidate.get("trackName") or candidate.get("name") or "")
    artist = similarity(track.artist, candidate.get("artistName") or "")
    album = similarity(track.album, candidate.get("albumName") or "")
    if artist < MIN_ARTIST_SCORE or title < MIN_TITLE_SCORE:
        return 0.0
    expected, actual = track.duration, candidate.get("duration")
    if expected and actual and abs(float(expected) - float(actual)) > 20:
        # A different edit/version (live, extended, remix) would desync.
        return 0.0
    score = (
        0.56 * title
        + 0.24 * artist
        + 0.15 * duration_score(track.duration, candidate.get("duration"))
        + 0.05 * album
    )
    if candidate.get("instrumental"):
        score *= 0.75
    return score


def is_lrc(text: str) -> bool:
    hits = sum(1 for line in (text or "").splitlines() if LRC_TIMESTAMP.match(line.strip()))
    return hits >= 2


def strip_lrc(text: str) -> str:
    lines = []
    for line in (text or "").splitlines():
        if LRC_META.match(line.strip()):
            continue
        line = LRC_TIMESTAMP.sub("", line).strip()
        if line:
            lines.append(line)
    return "\n".join(lines)


def count_lyric_lines(text: str) -> int:
    return sum(1 for line in (text or "").splitlines() if line.strip())


def usable(text: str | None) -> bool:
    if not text:
        return False
    plain = strip_lrc(text) if is_lrc(text) else text
    return len(plain.strip()) >= 20 and count_lyric_lines(plain) >= 2


# ---------------------------------------------------------------------------
# Library scanning


def probe_file(path: Path) -> dict:
    try:
        raw = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-show_entries",
                "format=duration:format_tags",
                "-of",
                "json",
                str(path),
            ],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        ).stdout
        data = json.loads(raw).get("format", {})
    except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
        return {}
    tags = {str(k).casefold(): str(v) for k, v in (data.get("tags") or {}).items()}
    duration = None
    try:
        duration = float(data.get("duration"))
    except (TypeError, ValueError):
        pass
    return {"tags": tags, "duration": duration}


def scan_library(root: Path) -> list[Track]:
    tracks: list[Track] = []
    for path in sorted(root.rglob("*")):
        if not path.is_file() or path.suffix.lower() not in AUDIO_EXTENSIONS:
            continue
        rel = path.relative_to(root)
        parts = rel.parts
        meta = probe_file(path)
        tags = meta.get("tags", {})
        artist = tags.get("artist") or tags.get("album_artist") or tags.get("albumartist") or ""
        album = tags.get("album") or ""
        title = tags.get("title") or path.stem
        duration = meta.get("duration")
        if not artist and len(parts) >= 3:
            artist = parts[0]
        if not album and len(parts) >= 3:
            album = parts[1]
        tracks.append(
            Track(
                path=path,
                rel=str(rel),
                artist=artist.strip(),
                title=title.strip(),
                album=album.strip(),
                duration=duration,
                isrc=(tags.get("isrc") or "").strip(),
            )
        )
    return tracks


# ---------------------------------------------------------------------------
# Providers


def http_json(url: str, headers: dict | None = None, timeout: float = HTTP_TIMEOUT):
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, **(headers or {})})
    with urllib.request.urlopen(request, timeout=timeout) as response:
        return json.loads(response.read().decode("utf-8", "replace"))


def lrclib_record_to_lyrics(track: Track, record: dict, url: str) -> Lyrics | None:
    synced_text = (record.get("syncedLyrics") or "").strip()
    plain_text = (record.get("plainLyrics") or "").strip()
    if usable(synced_text) and is_lrc(synced_text):
        text, synced = synced_text, True
    elif usable(plain_text):
        text, synced = plain_text, is_lrc(plain_text)
    else:
        return None
    return Lyrics(
        provider="lrclib",
        text=text,
        synced=synced,
        score=combined_score(track, record),
        matched_artist=record.get("artistName") or "",
        matched_title=record.get("trackName") or "",
        matched_album=record.get("albumName") or "",
        matched_duration=record.get("duration"),
        url=url,
        instrumental=bool(record.get("instrumental")),
    )


def lrclib_get(track: Track) -> Lyrics | None:
    params = {
        "artist_name": track.artist,
        "track_name": track.title,
        "album_name": track.album,
    }
    if track.duration:
        params["duration"] = str(round(track.duration))
    url = "https://lrclib.net/api/get?" + urllib.parse.urlencode(params)
    try:
        record = http_json(url)
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise
    if not isinstance(record, dict):
        return None
    lyrics = lrclib_record_to_lyrics(track, record, url)
    if lyrics:
        # /api/get matched server-side, but reject a wildly different length.
        if track.duration and record.get("duration"):
            if abs(track.duration - float(record["duration"])) > 20:
                return None
        lyrics.score = max(lyrics.score, 0.9)
    return lyrics


def lrclib_search(track: Track) -> Lyrics | None:
    queries = [
        {"track_name": track.title, "artist_name": track.artist},
        {"q": f"{track.artist} {track.title}"},
        {"q": track.title},
    ]
    candidates: list[tuple[float, dict]] = []
    seen: set[int] = set()
    for params in queries:
        url = "https://lrclib.net/api/search?" + urllib.parse.urlencode(params)
        try:
            records = http_json(url)
        except urllib.error.HTTPError:
            records = []
        if isinstance(records, dict):
            records = records.get("data") or []
        for record in records or []:
            if not isinstance(record, dict):
                continue
            record_id = record.get("id")
            if record_id in seen:
                continue
            seen.add(record_id)
            score = combined_score(track, record)
            if score >= MIN_COMBINED_SCORE and (record.get("syncedLyrics") or record.get("plainLyrics")):
                candidates.append((score, record))
        if candidates and max(score for score, _ in candidates) >= 0.9:
            break
        time.sleep(LRCLIB_DELAY)
    if not candidates:
        return None
    candidates.sort(key=lambda item: item[0], reverse=True)
    score, record = candidates[0]
    lyrics = lrclib_record_to_lyrics(track, record, "https://lrclib.net/api/search")
    if lyrics:
        lyrics.score = score
    return lyrics


def lrclib(track: Track, mode: str = "all") -> Lyrics | None:
    result = None
    if mode in ("all", "get"):
        result = lrclib_get(track)
    if result and result.synced:
        return result
    if mode in ("all", "search"):
        searched = lrclib_search(track)
        # A plain exact hit should not hide a synced version found by search.
        if searched and (result is None or (searched.synced and not result.synced)):
            result = searched
    return result


def lyrics_ovh(track: Track) -> Lyrics | None:
    url = "https://api.lyrics.ovh/v1/{}/{}".format(
        urllib.parse.quote(track.artist), urllib.parse.quote(track.title)
    )
    try:
        record = http_json(url)
    except urllib.error.HTTPError:
        return None
    text = (record.get("lyrics") or "").strip()
    if not usable(text):
        return None
    # lyrics.ovh appears to return plain lyrics only. Some mirrors include
    # timestamps, so detect instead of assuming.
    return Lyrics(
        provider="lyricsovh",
        text=text,
        synced=is_lrc(text),
        score=0.5,
        matched_artist=track.artist,
        matched_title=track.title,
        url=url,
    )


def embedded(track: Track) -> Lyrics | None:
    meta = probe_file(track.path)
    text = (meta.get("tags", {}).get("lyrics") or "").strip()
    if not usable(text):
        return None
    return Lyrics(
        provider="embedded",
        text=text,
        synced=is_lrc(text),
        score=1.0,
        matched_artist=track.artist,
        matched_title=track.title,
    )


def sidecar(track: Track) -> Lyrics | None:
    for suffix in (".lrc", ".LRC", ".txt", ".TXT"):
        candidate = track.path.with_suffix(suffix)
        if candidate.is_file() and candidate != track.path:
            try:
                text = candidate.read_text(encoding="utf-8", errors="replace").strip()
            except OSError:
                continue
            if usable(text):
                return Lyrics(
                    provider="sidecar",
                    text=text,
                    synced=is_lrc(text),
                    score=1.0,
                    matched_artist=track.artist,
                    matched_title=track.title,
                    url=str(candidate),
                )
    return None


PROVIDERS = {
    "embedded": embedded,
    "sidecar": sidecar,
    "lrclib": lrclib,
    "lyricsovh": lyrics_ovh,
}



def fetch_best(track: Track, verbose: bool = False) -> Lyrics | None:
    """Prefer time-matched lyrics, then curated plain text, then online plain.

    Embedded and sidecar lyrics are authoritative, but an unsynced tag should
    not hide a synced LRC from LRCLIB. The order is therefore:
      synced local -> synced LRCLIB -> plain local -> plain LRCLIB -> lyrics.ovh
    """

    def attempt(name: str) -> Lyrics | None:
        try:
            result = PROVIDERS[name](track)
        except Exception as error:  # provider failures must not stop a batch
            if verbose:
                print(f"    {name}: error {error}", file=sys.stderr)
            return None
        if result and verbose:
            kind = "lrc" if result.synced else "txt"
            print(
                f"    {name}: {kind} {result.score:.2f} "
                f"({count_lyric_lines(result.text)} lines)",
                file=sys.stderr,
            )
        return result

    local = [lyrics for lyrics in (attempt("sidecar"), attempt("embedded")) if lyrics]
    local_synced = next((lyrics for lyrics in local if lyrics.synced), None)
    if local_synced:
        return local_synced

    online = attempt("lrclib")
    time.sleep(LRCLIB_DELAY)
    if online and online.synced:
        return online

    if local:
        return local[0]
    if online:
        return online

    return attempt("lyricsovh")


# ---------------------------------------------------------------------------
# Output


def write_lyrics(track: Track, lyrics: Lyrics, out: Path | None, in_place: bool) -> str:
    target = track.path.with_suffix(".lrc" if lyrics.synced else ".txt") if in_place else None
    if not in_place and out is not None:
        target = (out / Path(track.rel)).with_suffix(".lrc" if lyrics.synced else ".txt")
    if target is None:
        return ""
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(lyrics.text.rstrip() + "\n", encoding="utf-8")
    return str(target)


def print_table(rows: list[dict]) -> None:
    if not rows:
        return
    widths = {
        "track": min(48, max(6, max(len(r["track"]) for r in rows))),
        "embedded": 9,
        "lrclib": 16,
        "lyricsovh": 11,
    }
    header = (
        f"{'track':<{widths['track']}}  {'embedded':<{widths['embedded']}}  "
        f"{'lrclib':<{widths['lrclib']}}  {'lyricsovh':<{widths['lyricsovh']}}"
    )
    print(header)
    print("-" * len(header))
    for row in rows:
        cells = []
        for name in ("embedded", "lrclib", "lyricsovh"):
            cell = row["providers"].get(name) or {}
            if not cell:
                cells.append("–")
            else:
                kind = "LRC" if cell.get("synced") else "TXT"
                cells.append(f"{kind} {cell.get('score', 0):.2f}")
        print(
            f"{row['track'][:widths['track']]:<{widths['track']}}  "
            f"{cells[0]:<{widths['embedded']}}  {cells[1]:<{widths['lrclib']}}  "
            f"{cells[2]:<{widths['lyricsovh']}}"
        )


# ---------------------------------------------------------------------------
# Commands


def cmd_probe(args: argparse.Namespace) -> int:
    root = Path(args.library).expanduser().resolve()
    tracks = scan_library(root)
    if args.limit:
        tracks = tracks[: args.limit]
    rows = []
    for index, track in enumerate(tracks, 1):
        print(f"[{index}/{len(tracks)}] {track.key}", file=sys.stderr)
        providers = {}
        for name in args.providers:
            try:
                if name == "lrclib":
                    result = lrclib(track, mode="all")
                else:
                    result = PROVIDERS[name](track)
            except Exception as error:
                result = None
                print(f"    {name}: error {error}", file=sys.stderr)
            if result:
                providers[name] = result.to_dict()
                if args.preview:
                    print(f"\n--- {track.key} [{name}] ---\n{result.text[:600]}\n", file=sys.stderr)
            if name == "lrclib":
                time.sleep(LRCLIB_DELAY)
        rows.append({"track": track.key, "path": str(track.path), "providers": providers})
    print_table(rows)
    for name in args.providers:
        found = sum(1 for row in rows if row["providers"].get(name))
        synced = sum(1 for row in rows if row["providers"].get(name, {}).get("synced"))
        print(f"{name}: {found}/{len(rows)} found, {synced} synced")
    if args.json:
        Path(args.json).write_text(json.dumps(rows, ensure_ascii=False, indent=2) + "\n")
        print(f"wrote {args.json}", file=sys.stderr)
    return 0


def cmd_fetch(args: argparse.Namespace) -> int:
    root = Path(args.library).expanduser().resolve()
    out = Path(args.out).expanduser().resolve() if args.out else None
    tracks = scan_library(root)
    if args.limit:
        tracks = tracks[: args.limit]
    results = []
    stats = {"found": 0, "synced": 0, "written": 0, "missing": 0}
    for index, track in enumerate(tracks, 1):
        print(f"[{index}/{len(tracks)}] {track.key}", file=sys.stderr)
        result = fetch_best(track, verbose=True)
        entry = {"track": track.key, "path": str(track.path)}
        if result:
            stats["found"] += 1
            stats["synced"] += int(result.synced)
            target = write_lyrics(track, result, out, args.in_place)
            if target:
                stats["written"] += 1
            entry.update(result.to_dict())
            entry["written"] = target
        else:
            stats["missing"] += 1
            entry["provider"] = None
        results.append(entry)
    if args.json:
        Path(args.json).write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n")
    for entry in results:
        status = entry.get("provider") or "missing"
        kind = "LRC" if entry.get("synced") else "TXT"
        print(f"{entry['track']}: {status} {kind}" if entry.get("provider") else f"{entry['track']}: missing")
    print(
        f"found {stats['found']}/{len(tracks)} "
        f"({stats['synced']} synced), wrote {stats['written']}, missing {stats['missing']}",
        file=sys.stderr,
    )
    return 2 if args.strict and stats["missing"] else 0


def cmd_show(args: argparse.Namespace) -> int:
    root = Path(args.library).expanduser().resolve()
    tracks = scan_library(root)
    needle = normalize(args.track)
    matches = [track for track in tracks if needle in normalize(track.key) or needle in normalize(track.rel)]
    if not matches:
        print(f"no track matching {args.track!r}", file=sys.stderr)
        return 1
    for track in matches[:5]:
        print(f"== {track.key} ({track.rel})")
        print(
            f"   artist={track.artist!r} title={track.title!r} album={track.album!r} "
            f"duration={track.duration} isrc={track.isrc!r}"
        )
        result = fetch_best(track, verbose=True)
        if result:
            print(json.dumps(result.to_dict(), ensure_ascii=False))
            print(result.text[: args.chars])
        else:
            print("   no lyrics found")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)

    probe = sub.add_parser("probe", help="compare providers without writing anything")
    probe.add_argument("--library", required=True)
    probe.add_argument("--providers", default="embedded,lrclib,lyricsovh")
    probe.add_argument("--limit", type=int, default=0)
    probe.add_argument("--preview", action="store_true", help="print a snippet per hit")
    probe.add_argument("--json")
    probe.set_defaults(func=cmd_probe)

    fetch = sub.add_parser("fetch", help="fetch the best lyrics and optionally write sidecars")
    fetch.add_argument("--library", required=True)
    fetch.add_argument("--out", help="mirror directory for .lrc/.txt files")
    fetch.add_argument("--in-place", action="store_true", help="write next to the audio files")
    fetch.add_argument("--limit", type=int, default=0)
    fetch.add_argument("--json")
    fetch.add_argument(
        "--strict", action="store_true", help="exit 2 when any track has no lyrics"
    )
    fetch.set_defaults(func=cmd_fetch)

    show = sub.add_parser("show", help="inspect one track")
    show.add_argument("--library", required=True)
    show.add_argument("--track", required=True)
    show.add_argument("--chars", type=int, default=1200)
    show.set_defaults(func=cmd_show)

    return parser


def main(argv: Iterable[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(list(argv) if argv is not None else None)
    if getattr(args, "providers", None):
        args.providers = [name.strip() for name in args.providers.split(",") if name.strip()]
        unknown = [name for name in args.providers if name not in PROVIDERS]
        if unknown:
            parser.error(f"unknown provider(s): {', '.join(unknown)}")
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
