# Changelog

## Unreleased

First release. Replaces `bibliotheque.py` and `version_libre.py` of
ONTBibleApp, and their shared client `asc.py`.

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
- `pommier config`: key import (verified, then copied `0600`), key id,
  issuer, app, `check` against Apple, `reset`. Every value says whether it
  comes from the environment or the config file.
- `--json` on every command, with stable error codes; `--app`, `--quiet`,
  `--verbose`; shell completions.
- The JWT is renewed two minutes before its twenty-minute limit, before
  every request.
- Lists follow `links.next` to the end (the Python read one page of 200).
- Apple's error responses are shown in full, `source.pointer` included.
- Release binaries: Linux x86_64 and ARM64 (static musl), macOS ARM64, each
  with a SHA-256 checksum and a provenance attestation; a GitHub Action
  (`gloiiire/pommier@vX`) installs a pinned one.
