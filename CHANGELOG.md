# Changelog

## 1.1.0 — 2026-12-16

### Fixed
- A **read** that fails for a passing reason — the network, a timeout, a
  429 or a 5xx from Apple — is tried twice more, 2 then 6 seconds later.
  Pinkha's CI lost two jobs on 15 and 16 December 2026 to a `GET` that
  timed out at Apple and passed when re-run by hand. Writes are never
  retried: a `POST` whose answer was lost may have created the object.

### Added
- `pommier event push -f event.json --version 1.2.0` — the **in-app event**
  of a release: the "Major Update" card in App Store search. From an event
  file in the app's repository, it creates the event (or finds it again by
  its reference name, so running twice never creates two), writes the texts
  on named locales, uploads the card (1920×1080) and the details page
  (1080×1920) only when they changed, and drops the event into the open
  review submission. `pommier submit` then sends it with the version;
  `--submit` sends it alone. Text lengths (30 / 50 / 120) and PNG sizes are
  checked before any request.
- `pommier event push --no-review` prepares the event without touching any
  review submission, and `pommier event delete` removes an event that is
  still editable (withdrawn from the open submission first). An event in
  review, approved or published is never deleted.
- An event sent to review must carry a `deep_link`: Apple accepts the event
  without one, then refuses its review (`ENTITY_ERROR.ATTRIBUTE.REQUIRED`).
  pommier now refuses first, before any request; `--no-review` still
  prepares an event without it.
- An Apple refusal now prints its **associated errors**
  (`meta.associatedErrors`): "This resource cannot be reviewed, please check
  associated errors" used to stop there, without naming the missing field.
- By default an event only goes out on `x.y.0` versions: Apple keeps the
  "Major Update" badge for notable updates. A patch release prints
  `Skipped` and exits 0; `"when": "always"` in the file overrides it.

## 1.0.5 — 2026-12-10

### Fixed
- A private key given **in base64** (`ASC_PRIVATE_KEY_BASE64`) is decoded
  the way Python and Ruby do: characters outside the base64 alphabet are
  ignored, padding is optional, and literal `\n` / `\r` sequences are
  dropped. A secret written for fastlane was refused with
  `InvalidKeyFormat` on Pinkha's CI while Apple accepts the key. The result
  is still kept only if it decodes to a PEM (`BEGIN`), so noise never
  becomes a key.

### Changed
- The Homebrew formula installs the **release binary** instead of compiling
  the sources: it no longer depends on Homebrew's `rust`. That `rust` used to
  take `/opt/homebrew/bin` in front of rustup, without any cross target, and
  `brew uninstall rust` was refused because of pommier.

## 1.0.4 — 2026-12-10

### Fixed
- The Kiro spec now **keeps itself up to date**: it carries the version that
  wrote it on its first line, and pommier rewrites it on any run when it was
  written by another version — once installed, never created unasked. The
  formula's `post_install` could not do it: Homebrew runs it in a sandbox
  that denies `~/.fig` ("Operation not permitted", measured on 1.0.3). It is
  removed.

## 1.0.3 — 2026-12-10

### Added
- `pommier completions kiro`: the autocomplete spec for **Kiro** (Amazon's
  terminal autocomplete, heir of Fig), generated from the CLI's own grammar
  — it cannot lag behind the commands. `--install` writes it to
  `~/.fig/autocomplete/build/pommier.js`.

## 1.0.2 — 2026-12-10

### Added
- `--verbose` shows **every call to Apple** — method, path, status, time —
  on stderr (so `--json` stays clean), plus the details the old scripts
  printed: an accessibility declaration's non-boolean attributes (on Mac,
  `supportsLargerText` is `null`, not absent).
- `review --show-contact`: the review contact's name, e-mail and phone, **on
  a terminal only** — never in a CI log, even when asked.

## 1.0.1 — 2026-12-10

### Fixed
- A version **in review** refused by `submit` is no longer described as
  "approved": the reason and the hint now say it is in review, and that it
  can be withdrawn in App Store Connect. Found on the first real submission
  made by pommier (La Bible ONT 1.0.10, 10 December 2026).

## 1.0.0 — 2026-12-10

First release. Replaces the nine App Store Connect scripts of ONTBibleApp
(`.github/scripts/`, compared at commit `3b03b7f`), and serves Pinkha.

### Added
- `pommier versions`: the app's versions newest first (sorted by creation
  date — Apple's order is not guaranteed), with the locales of the editable
  and in-review ones.
- `pommier available <number>`: exit 0 if the version number is free, 3 if a
  released version holds it, 1 if the answer is unknown.
- `pommier assets status`: the Asset Library's images and states, and the
  editable version a placement would target.
- `pommier assets push`: upload (deduplicated by file name, the most
  advanced copy kept, never an archived one), place on named locales
  (`--locale`, default the app's primary locale, or `--all-locales`),
  `--submit` for review, `--upload-only`, `--dry-run`. **Re-runnable**: a
  slot already holding the same image is "already placed"; a slot held by
  another image is freed, then set.
- `pommier login`: finds `AuthKey_*.p8` where Apple's tools and people put
  them, reads the key id from the file name, takes the issuer from the
  clipboard when it is there, checks the key with Apple, lists the apps.
- `pommier build wait`: until `VALID`, 90 minutes by default; `--no-wait`
  for a build named by hand.
- `pommier beta`: beta group by exact name (two homonyms are refused), test
  notes from a commit subject, attachment retried while Apple propagates the
  build, beta review requested once.
- `pommier submit`: version reused, renamed or created per platform and
  number; screenshots counted before any write when possible; review contact
  from the store file (`$VAR` from the environment); notes and what's new
  written only into empty fields; `--asset <file name>` joins named
  showcase images to the same submission.
- `pommier listing push`: texts per named locale (created if missing), app
  info, content rights, category, age rating, free price, screenshots
  replaced rather than stacked.
- `pommier accessibility`: the URL set only if it answers 200; flags matched
  on the names Apple returns, never guessed.
- `pommier review`: beta review information, builds, versions with the build
  under review, submissions and their items — read-only.
- `pommier api <path>`: GET any App Store Connect path, raw JSON — like
  `gh api`, read-only.
- `--dry-run` on `assets push`, `submit`, `beta` and `listing push`: every
  read is real, nothing is written, and the output says exactly what would be.
- `pommier config`: key import (verified, then copied `0600`), key id,
  issuer, app, `check` against Apple, `reset`. Every value says whether it
  comes from the environment or the config file.
- `--json` on every command, with stable error codes; `--app`, `--quiet`,
  `--verbose`; shell completions.
- The API key may come as `ASC_PRIVATE_KEY`, `ASC_PRIVATE_KEY_BASE64` or
  `ASC_PRIVATE_KEY_PATH`; a base64-encoded key is decoded.
- The JWT is renewed two minutes before its twenty-minute limit, before
  every request.
- Lists follow `links.next` to the end (the Python read one page of 200).
- Apple's error responses are shown in full, `source.pointer` included.

### Learned against the real API (10 December 2026, on La Bible ONT)
- A placement slot holds one image per type: a second placement is refused
  with `409 STATE_ERROR.ASSETS_PER_PLACEMENT_LIMIT_EXCEEDED`. The Python
  swallowed it on every run after the first.
- Placements are only readable per image
  (`appAssetLibraryImages/{id}/placements`; `GET_COLLECTION` is refused), and
  carry their localization only with `include=appStoreVersionLocalization`.
- Review submission items carry no relationship without
  `include=appStoreVersion,appAssetLibraryImage`: the "already submitted?"
  check never saw anything — in the Python too.
- A file name is not an identity: the library held eight `01.png`, some
  `ARCHIVED`.
- A draft must never take a number already on sale (the Python looked for a
  draft first).
- macOS offers no *Larger Text* accessibility flag; without `--supports`,
  `accessibility` no longer touches the published label.
- The ONT showcase placements of 9 December are on 1.0.10 **fr-FR**.
- Release binaries: Linux x86_64 and ARM64 (static musl), macOS ARM64, each
  with a SHA-256 checksum and a provenance attestation; a GitHub Action
  (`gloiiire/pommier@vX`) installs a pinned one.
