# Lyrics pilot (local only)

Standalone probe used to choose the providers. The production implementation
now lives in `Server/src/lyrics` (cached `track_lyrics` rows + low-priority
`fetch_lyrics` jobs) and `client/src/lib/components/layout/LyricsPanel.svelte`.
This script remains useful for testing a library outside the app; it reads a
music directory and writes `.lrc`/`.txt` sidecars to a separate directory.

## Result on the local test library

Library: `~/Downloads/flac-server-depricated/runtime/library` (13 FLAC tracks,
German rock/metal plus a few small artists).

| Source | Found | Time-matched (LRC) | Notes |
|---|---:|---:|---|
| Embedded file tags | 2/13 | 0 | Authoritative plain text (`lyrics` tag) |
| **LRCLIB** | **12/13** | **10** | Best result: free, no key, plain + synced |
| lyrics.ovh | 8/13 | 0 | Plain fallback, no timestamps |
| Netease | 0/13 | 0 | Search returned unrelated tracks for every query |
| Genius | – | – | Cloudflare HTML instead of API/JSON |
| Musixmatch | – | – | 503 TLS/hostname error; official API needs a key |
| Kugou / QQ Music | – | – | DNS timeout / empty response |
| ChartLyrics | – | – | Broken TLS certificate |

Combined fallback chain: **12/13 functional lyrics, 10/13 time-matched**.
The only miss is `nos3bleeed – I Won't Wake Up` (no entry on LRCLIB or
lyrics.ovh). A manual sidecar or an embedded tag is the practical fallback.

`probe` output for the library:

```
track                          embedded   lrclib            lyricsovh
-----------------------------------------------------------------------
And One - Bad Girl             –          LRC 1.00          TXT 0.50
Artemas - time alone w u       –          LRC 1.00          TXT 0.50
Clover! - Pretty Scene Girl!   –          LRC 1.00          TXT 0.50
Eisbrecher - Böse Mädchen      –          LRC 1.00          TXT 0.50
Maschinist - Falscher Prophet  TXT 1.00   LRC 1.00          –
Stahlmann - Schwarz            –          LRC 1.00          TXT 0.50
Stahlmann - Süchtig            –          LRC 1.00          TXT 0.50
Stahlmann - Bastard            –          LRC 1.00          TXT 0.50
TILL LINDEMANN - Nass          –          LRC 1.00          –
Völkerball - Gammelfleisch     TXT 1.00   TXT 1.00          –
nos3bleeed - I Won't Wake Up   –          –                 –
overtonight - peaky blinders   –          LRC 1.00          TXT 0.50
pooterdabooter - ur so vacant  –          TXT 1.00          –
```

## Usage

```bash
# Compare providers, write a JSON report, change nothing
scripts/lyrics/lyrics_tool.py probe \
  --library ~/Downloads/flac-server-depricated/runtime/library \
  --providers embedded,lrclib,lyricsovh \
  --json /tmp/lyrics-probe.json

# Fetch best lyrics into a mirror directory (library stays untouched)
scripts/lyrics/lyrics_tool.py fetch \
  --library ~/Downloads/flac-server-depricated/runtime/library \
  --out /tmp/sonzeer-lyrics

# Write .lrc/.txt next to the audio files (explicit opt-in)
scripts/lyrics/lyrics_tool.py fetch --library ~/Music --in-place

# Inspect one track
scripts/lyrics/lyrics_tool.py show --library ~/Music --track "Stahlmann - Schwarz"
```

Requirements: Python 3.10+ and `ffprobe` on `PATH`. Only the standard library is
used for HTTP and metadata.

## Matching rules

* Prefer synced LRC over plain text, even when the file already has an
  unsynced `lyrics` tag.
* Prefer curated local text (sidecar/embedded) over an online plain text.
* LRCLIB is queried first with exact `artist/title/album/duration`
  (`/api/get`), then with search and fuzzy ranking.
* Candidates must pass title and artist similarity gates and a duration check
  (20 s maximum drift); candidates are ranked by title, artist, duration and
  album similarity.
* A `User-Agent` is sent and requests are spaced ~0.45 s apart.

Unit tests for matching/parsing:

```bash
python3 -m unittest discover -s scripts/lyrics -p 'test_*.py'
```

## Production implementation (0.5.0)

1. `track_lyrics` caches the chosen result per track, including negative
   `missing`/`instrumental` outcomes.
2. `fetch_lyrics` is a low-priority job enqueued after audio is filed, on
   missing GETs, and by a startup backfill for existing libraries.
3. `GET /api/v1/tracks/{id}/lyrics` and `POST .../lyrics/refresh` are exposed
   through OpenAPI; admins can bulk queue with `POST /api/v1/admin/lyrics/backfill`.
4. The client panel follows `player:position`, seeks on line click, and falls
   back to plain text when no timestamps are available.
5. Lyrics stay out of list endpoints and are cached per track on both sides.

LRCLIB has no SLA and asks clients to be polite. Cache results in the database
and avoid re-querying on every playback.
