# Changelog

## Unreleased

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
- `pommier assets push`: upload (deduplicated by file name), place on named
  locales (`--locale`, default the app's primary locale, or
  `--all-locales`), `--submit` for review, `--upload-only`, `--dry-run`.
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
  written only into empty fields; `--assets` joins the showcase to the same
  submission.
- `pommier listing push`: texts per named locale (created if missing), app
  info, content rights, category, age rating, free price, screenshots
  replaced rather than stacked.
- `pommier accessibility`: the URL set only if it answers 200; flags matched
  on the names Apple returns, never guessed.
- `pommier review`: beta review information, builds, versions with the build
  under review, submissions and their items — read-only.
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
- Release binaries: Linux x86_64 and ARM64 (static musl), macOS ARM64, each
  with a SHA-256 checksum and a provenance attestation; a GitHub Action
  (`gloiiire/pommier@vX`) installs a pinned one.
