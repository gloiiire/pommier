# pommier

App Store Connect from any terminal — your Mac or a CI runner. One static
binary, no Python, no runtime.

Made for **Apple developers**. When the same app also ships on Android,
`pommier playstore` (coming in 1.x) will drop it on Google Play too — same
tool, same habits.

| | |
|---|---|
| latest release | **1.0.5** (Homebrew, GitHub Action) |
| on `main`, not released yet | `event push`, `event delete`, read retries — coming in **1.1.0** |

```
pommier login                 find your API key, check it with Apple, pick the app
pommier versions              the app's versions, newest first, with the locales of live ones
pommier available 1.0.11      is this version number still free? (exit 3 if taken)

pommier build wait <n>        wait until Apple has processed a build (90 min by default)
pommier beta <n> -g Beta      attach a build to a beta group, request beta review
pommier submit <n> -f store.json [--asset en-tete.png]
                              version, review contact, what's new, App Store review
pommier review                beta and App Store review status (read-only)

pommier listing push -f store.json --version 1.0.11 [--screenshots]
                              texts, app info, category, age, price, screenshots
pommier event push -f event.json --version 1.2.0 [--submit | --no-review]
                              the in-app event of a release (1.1.0, on main)
pommier event delete -f event.json --version 1.2.0
                              remove that event while it is still editable
pommier accessibility --url … --supports dark-interface
                              the accessibility label — only flags Apple names
pommier assets status | push  the Asset Library: showcase images and placements

pommier api <path>            GET any API path, raw JSON — like gh api
pommier config                the API key, the issuer, the app — and where each comes from
```

Every command that writes has `--dry-run`: all reads are real, nothing is
written, and the output says exactly what would be.

## Why it exists

It replaces a set of Python scripts that had grown into a library without a
name, a version or a boundary. Two defects in them shaped this tool:

**A client that failed in two incompatible ways.** `get()` raised
`requests.HTTPError` (an `Exception`); `post()` and `patch()` raised
`SystemExit` (a `BaseException`, *not* an `Exception`). Nothing in their
signatures said so. On 8 December 2026 a 409 went straight through an
`except Exception` and failed a job whose script promised never to fail.
In pommier every operation returns `Result<T, Error>`: one failure channel,
written in the type. Forgetting to handle it does not compile.

**A rank where a name was promised.** The placement code was documented as
"the French localization of the version in preparation" and took
`locs[0]` — the first one Apple happened to return — and `versions[0]`,
unsorted. Apple guarantees neither order. Found independently by two
sessions (Pinkha's and ONT MANAGER). A type alone does not close it —
`get("fr-FR").unwrap_or(first)` would bring the silent fallback back. What
closes it is an explicit decision:

- localizations expose **no position**: you look one up by code, and a
  missing code is an error that lists the ones present — never another
  language instead;
- the editable version must be **exactly one**: zero or two is an error;
- every placement line **prints** the version and the locale it used;
- every foreseeable refusal (missing locale, no editable version, bad file)
  happens **before the first write**.

> On désigne par nom, jamais par rang ; un nom absent est une erreur,
> jamais un repli.

## Install

```sh
brew install gloiiire/pommier/pommier      # macOS arm64 / Linux: the release binary, nothing to compile
```

In GitHub Actions, a pinned, checksum-verified release binary
(Linux x86_64/ARM64 static musl, or macOS ARM64). Pin the Action by commit,
as a tag can move:

```yaml
- uses: gloiiire/pommier@530da887e1ac5b365b6e2286588087ff8138305c # v1.0.5
  with:
    version: 1.0.5
- run: pommier available "$VERSION" --json
  env:
    ASC_KEY_ID: ${{ secrets.ASC_KEY_ID }}
    ASC_ISSUER_ID: ${{ secrets.ASC_ISSUER_ID }}
    ASC_PRIVATE_KEY: ${{ secrets.ASC_PRIVATE_KEY }}
    POMMIER_APP: com.example.App
```

A release job, end to end:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="diagrams/ci-dark.svg">
  <img src="diagrams/ci-light.svg" alt="In a GitHub Actions job, the step uses gloiiire/pommier pinned by commit: it downloads the release binary, checks its SHA-256 and puts pommier on the PATH. The repository secrets ASC_KEY_ID, ASC_ISSUER_ID and ASC_PRIVATE_KEY reach the job as environment variables. The job then runs six commands in order: pommier available 1.2.0, which checks the number is still free and exits 3 if it is taken; pommier build wait, until Apple has processed the build; pommier beta with a beta group, for beta review; pommier listing push with store.json, the product page; pommier event push with event.json, the in-app event, queued; and pommier submit with store.json, which sends the version and the event to review. Every command talks to the App Store Connect API and, with --json, prints one JSON object.">
</picture>

## The store file

Texts belong to the app, not to pommier: they live in a JSON file of the
app's repository, reviewed in diffs like code. `listing push` writes them;
`submit` reads the review contact and the "what's new" from it.

```json
{
  "locales": {
    "fr-FR": {
      "subtitle": "…", "description": "…", "promotional_text": "…", "keywords": "…",
      "support_url": "…", "marketing_url": "…", "privacy_policy_url": "…",
      "whats_new": { "1.0.11": "…", "default": "…" }
    }
  },
  "content_rights": "DOES_NOT_USE_THIRD_PARTY_CONTENT",
  "category": "PRODUCTIVITY",
  "age_rating": { "violenceRealistic": "NONE", "gambling": false },
  "price": { "tier": "free", "base_territory": "FRA" },
  "review": {
    "contact_first_name": "…", "contact_last_name": "…",
    "contact_email": "$ASC_CONTACT_EMAIL", "contact_phone": "$ASC_CONTACT_PHONE",
    "demo_account_required": false, "notes": "…"
  },
  "screenshots": { "IOS": { "APP_IPHONE_67": "Captures/iphone-6.9" } }
}
```

- A value starting with `$` is read from the environment: a public
  repository holds no e-mail and no phone number.
- Unknown fields are refused, and every text is measured against Apple's
  limit **before** anything is sent (Apple's own refusal names neither the
  field nor the limit).
- Review notes and "what's new" are written **only into empty fields** —
  what a hand wrote is never replaced.
- `age_rating` is passed as is, under Apple's own field names: pommier
  guesses none.

## The in-app event

> On `main`, released in **1.1.0**. Not in 1.0.5.

The "Major Update" card that shows in App Store search when a release
brings something new. Like the store file, it lives in the app's
repository:

```json
{
  "reference_name": "Major update {version}",
  "badge": "MAJOR_UPDATE",
  "when": "minor",
  "deep_link": "myapp://whats-new",
  "primary_locale": "fr-FR",
  "starts_in_days": 3,
  "duration_days": 14,
  "locales": {
    "fr-FR": {
      "name": "Version {version}",
      "short_description": "…",
      "long_description": "…",
      "card": "event/card.png",
      "details": "event/details.png"
    }
  }
}
```

Only `locales` is required; `{version}` is replaced by `--version`.

| | |
|---|---|
| texts | name 30 characters, short description 50, long description 120 |
| images | card 1920×1080 (16:9), details page 1080×1920 (9:16) |
| `when` | `minor` (default): `x.y.0` only · `always`: every version |
| dates | starts today + `starts_in_days` (or `--start 2026-12-14`), lasts `duration_days` (31 at most) |
| `territories` | omitted: every territory |
| `deep_link` | where the event opens the app; Apple refuses to review an event without one, so pommier refuses first (not needed with `--no-review`) |
| `purpose`, `priority`, `purchase_requirement` | Apple demands them before review; default `APPROPRIATE_FOR_ALL_USERS`, `NORMAL`, `NO_COST_ASSOCIATED` |

```sh
pommier event push -f event.json --version 1.2.0 --dry-run
pommier event push -f event.json --version 1.2.0     # queued, not sent
pommier submit 261210.0900 -f store.json             # sends both together
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="diagrams/event-dark.svg">
  <img src="diagrams/event-light.svg" alt="event.json, in the app's repository, is read by pommier event push, which creates the in-app event or updates it: a draft with its texts, its card and its details page, found again by its reference name. The event is then queued into the open review submission, of which there is one per platform, next to version 1.2.0; it is not sent. pommier submit then sends both, the event and the version, to Apple review.">
</picture>

Apple accepts one open review submission per platform: the event is
dropped into it and waits for the version. `--submit` sends it alone. The
`--no-review` prepares the event and touches no submission, and
`pommier event delete -f event.json --version 1.2.0` removes an event that
is still editable — never one that left for review. The
event is found again by its reference name, so a second run updates the
draft instead of creating another; one already in review is left as it is.

## Shell completion

```sh
pommier completions zsh|bash|fish      # installed by Homebrew
pommier completions kiro --install     # Kiro (Amazon) drop-down — once; it then follows every upgrade
```

The Kiro spec is generated from the same grammar as the shell scripts, so it
never lags behind the commands.

## Credentials

An App Store Connect API key (App Manager or Admin role), from
*Users and Access → Integrations → App Store Connect API*.

```sh
pommier config key ~/Downloads/AuthKey_ABC123DEFG.p8   # verified, copied 0600
pommier config issuer 69a6de7f-…                        # the issuer id (a UUID)
pommier config app com.example.App
pommier config check                                    # signs a token, asks Apple
```

The environment always wins over the config file, and `pommier config` says
which one each value comes from:

| variable | content |
|---|---|
| `ASC_KEY_ID` | the key id (10 characters) |
| `ASC_ISSUER_ID` | the issuer id |
| `ASC_PRIVATE_KEY` | the **content** of the `.p8` (CI secrets) |
| `ASC_PRIVATE_KEY_PATH` | or a path to it |
| `POMMIER_APP` | the bundle id (`--app` overrides it) |

The config lives in `~/.config/pommier/` (`$XDG_CONFIG_HOME` respected),
directory `0700`, files `0600`. The key is never printed, not even by
`{:?}`.

## The Asset Library

Since October 2026 a product page carries images beyond its screenshots.
They live at **two levels**, and both are needed:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="diagrams/assets-dark.svg">
  <img src="diagrams/assets-light.svg" alt="The file header.png is uploaded by assets push into the app's Asset Library, once, for the whole app. From the library, a placement puts it on a named locale of a version: in version 1.2.0, the fr-FR localization holds the placement PRODUCT_PAGE_HEADER. The en-US localization of the same version has no placement, so nothing shows there.">
</picture>

An image in the library is not an image on the page. Without a placement on
a named localization, Apple keeps it — approved — and shows it nowhere.

```sh
pommier assets push \
  --header en-tete-3840x1646.png \
  --search recherche-3840x2560.png \
  --extra  universelle-5244x2950.png \
  --locale fr-FR --submit
```

- `--header` → `PRODUCT_PAGE_HEADER_ASSET`, `--search` →
  `APP_STORE_SEARCH_RESULTS_ASSET`. Apple's enum has ten values; the others
  are advertising. Nothing designates an image "good everywhere", so
  `--extra` uploads to the library **without** a placement. A log with two
  placements for three images is correct, not truncated.
- No `--locale`: the app's **primary locale**, by name, printed.
  `--all-locales` places on every localization of the editable version.
- An image already in the library (same file name) is reused — the most
  advanced copy, never an archived one — even `APPROVED`: Apple accepts a
  placement on it.
- **Re-runnable.** A slot holds one image per type (Apple answers
  `409 STATE_ERROR.ASSETS_PER_PLACEMENT_LIMIT_EXCEEDED` otherwise): pommier
  reads who holds it — the same image is "already placed", another one is
  freed first.
- `--upload-only` needs no editable version. `--dry-run` writes nothing.
- A refused placement does not stop the others; the run fails at the end
  with Apple's answer **in full** under each `✗`.

What is known about this API was learned from Apple's error responses, not
its documentation (`category` and `assetLibrary` rather than `assetCategory`
and `appAssetLibrary`; no checksum, unlike screenshots; no API token on the
signed upload URLs). It is recorded in `src/domain/showcase.rs` and
`src/asc/mod.rs`, next to the code it constrains.

## For scripts and CI

`--json` prints exactly one JSON object on stdout, stable from 1.0.

A read (`GET`) that fails for a passing reason — the network, a timeout, a
429 or a 5xx — is tried twice more, 2 then 6 seconds later (on `main`, 1.1.0).
A write is never retried: a `POST` whose answer was lost may have created the
object. When Apple refuses, its **associated errors** are printed too: they
name the field it wants.

On failure:

```json
{ "error": { "code": "locale-missing", "message": "…", "reason": "…", "hint": "…" } }
```

| exit | meaning |
|---|---|
| 0 | done |
| 1 | failed — see `error.code` |
| 2 | usage error |
| 3 | `available`: the number is **taken** — an answer, not a failure |

Error codes:

| family | codes |
|---|---|
| credentials, config | `no-credentials`, `bad-credentials`, `bad-config`, `missing-env`, `no-app`, `usage` |
| Apple, the network | `unauthorized`, `forbidden`, `network`, `apple-refused`, `unreadable-response`, `app-not-found` |
| versions, builds | `invalid-version`, `version-taken`, `no-editable-version`, `ambiguous-versions`, `build-not-found`, `build-failed`, `beta-group-missing`, `ambiguous-beta-groups` |
| files, texts | `invalid-store-file`, `invalid-event-file`, `text-too-long`, `invalid-locale`, `locale-missing`, `whats-new-missing`, `no-screenshots`, `asset-missing`, `accessibility-incomplete` |
| the event | `event-locked` (in review or published: never deleted) |

pommier fails honestly. If a job must not fail because a showcase image did
not go through, say so where it is read: `continue-on-error: true` on that
step.

## Parity with the Python scripts

pommier ports the nine scripts of `ONTBibleApp/.github/scripts/` as they
were at commit **`3b03b7f`** (9 December 2026) — deliberately **before**
`5dfb0c5`, which fixed the `locs[0]` defect in the scripts themselves. The
comparison is made against the code that had the defect, which is the one
the three failed releases ran. Pinkha's port (`pinkha-app/pinkha`, branch
`device`) contributed the base64 key, the beta-group propagation retry,
category / age / price, and the showcase joined to the version's submission.

| script | command |
|---|---|
| `asc.py` | `src/asc/` — token renewed before every request, lists followed to the end |
| `version_libre.py` | `available` |
| `bibliotheque.py` | `assets status`, `assets push` |
| `beta.py` | `beta` (and `build wait`) |
| `soumettre.py` | `submit` |
| `fiche.py` | `listing push` |
| `accessibilite.py` | `accessibility` |
| `revue.py` | `review` — without printing the contact's e-mail or phone (CI logs are public) |

## Google Play

pommier is an Apple developer's tool first. For the apps that also go to
Android, Google Play will come as a sub-command, `pommier playstore …`, in
1.x — not in 1.0. Its authentication (OAuth2 service account) and its
transactional *edits* differ enough from App Store Connect to deserve their
own adapter rather than a shared abstraction guessed in advance.

## Scope

[`asc`](https://github.com/rorkai/App-Store-Connect-CLI) (homebrew-core)
already covers metadata, screenshots, TestFlight and submissions well.
pommier does not redo it. It covers what `asc` does not: the **Asset
Library** and its placements, and the guard on version numbers — with the
typed domain above.

## Architecture

Ports and adapters. The domain is typed and does no I/O; the HTTP adapter is
the only place that knows Apple's JSON.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="diagrams/architecture-dark.svg">
  <img src="diagrams/architecture-light.svg" alt="main, the CLI grammar written with clap, calls commands, where each command is one scenario with no HTTP and no Apple JSON. Commands decide with the domain, made of Locale, Version, Placement and Event, typed and without I/O, and talk to domain::port, the AppStore and Events traits that say what pommier expects of Apple. Two things implement the port: asc::Asc, the only code that knows Apple's JSON, and a Fake used by the tests, which records every write. asc::Asc sends through the Client, which signs a JWT for every call and retries reads twice, and the Client talks to the App Store Connect API over HTTPS.">
</picture>

The orchestrations (`assets push`, `event push`…) are tested against fakes
that record every write — including the guarantee that a missing locale
writes nothing.

The terminal output follows cocker's UX charter (`ui.rs`), with one
deliberate departure: no dimmed grey on anything you must read.

The diagrams are written in [D2](https://d2lang.com) (`diagrams/*.d2`) and
rendered twice, dark and light, with text at 22 px, 3 px strokes and at
least 13:1 contrast: `uv run diagrams/render.py`.

## License

MIT — Gloire Bikouta.
