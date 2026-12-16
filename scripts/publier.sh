#!/usr/bin/env bash
#
# Publier une version de `pommier`, du code jusqu'à `brew upgrade`.
#
#     ./scripts/publier.sh 1.0.0           publier
#     ./scripts/publier.sh 1.0.0 --essai   dire ce qui serait fait, sans rien toucher
#
# ## Les deux dépôts
#
#     gloiiire/pommier            le code      ← version dans Cargo.toml + CHANGELOG, tag signé
#     gloiiire/homebrew-pommier   la formule   ← version et empreintes de Formula/pommier.rb
#
# Une version publiée, c'est **les deux à la fois**, plus les binaires de la
# release, que les CI ET Homebrew téléchargent. D'où l'ordre : le code est
# poussé et tagué, la release construite, et seulement ensuite la formule
# désigne ses binaires — elle ne compile rien, donc ne dépend pas de `rust`.
#
# ## Ce que le script refuse — toujours AVANT la première écriture
#
# - une version qui n'est pas `X.Y.Z`, ou pas plus grande que l'actuelle ;
# - un CHANGELOG sans section `## Unreleased` à baptiser ;
# - un arbre de travail modifié, dans l'un ou l'autre dépôt ;
# - une branche autre que `main`, ou en retard sur `origin/main` ;
# - un code qui ne passe pas `fmt --check`, `clippy -D warnings` ou les tests.
set -euo pipefail

# ── L'interface, selon la charte de cocker ───────────────────────────────
if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  vert=$'\033[32m'; rouge=$'\033[31m'; cyan=$'\033[36m'; gras=$'\033[1m'; fin=$'\033[0m'
else
  vert=''; rouge=''; cyan=''; gras=''; fin=''
fi
fait()  { printf ' %s✓%s %s\n' "$vert" "$fin" "$1"; }
etape() { printf ' %s→%s %s\n' "$cyan" "$fin" "$1"; }
echec() {
  printf ' %s✗ %s%s\n' "$rouge" "$1" "$fin" >&2
  [ -n "${2:-}" ] && printf '   reason : %s\n' "$2" >&2
  [ -n "${3:-}" ] && printf '   hint   : %s\n' "$3" >&2
  exit 1
}

# ── Les arguments ────────────────────────────────────────────────────────
VERSION="${1:-}"
ESSAI=0
[ "${2:-}" = "--essai" ] && ESSAI=1
[ -n "$VERSION" ] || echec "No version given" "" "./scripts/publier.sh 1.0.0 [--essai]"
VERSION="${VERSION#v}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] \
  || echec "Version $VERSION is not X.Y.Z" "" "for example: ./scripts/publier.sh 1.0.0"
TAG="v$VERSION"
AUJOURDHUI=$(date +%Y-%m-%d)

# ── Les deux dépôts ──────────────────────────────────────────────────────
CODE="$(cd "$(dirname "$0")/.." && pwd)"
TAP="${POMMIER_TAP:-$CODE/../homebrew-pommier}"
FORMULE="$TAP/Formula/pommier.rb"
[ -f "$FORMULE" ] || echec "Formula not found" "$FORMULE does not exist" \
  "clone it next to pommier: gh repo clone gloiiire/homebrew-pommier \"$TAP\""

exiger_propre() {  # $1 = dossier, $2 = nom lisible
  local d="$1" nom="$2"
  [ -z "$(git -C "$d" status --porcelain)" ] \
    || echec "$nom has uncommitted changes" "$(git -C "$d" status --short | head -3 | tr '\n' ' ')" \
       "commit or stash them first"
  local branche; branche=$(git -C "$d" branch --show-current)
  [ "$branche" = main ] || echec "$nom is on $branche, not main" "" "git -C \"$d\" switch main"
  git -C "$d" fetch -q origin main
  [ "$(git -C "$d" rev-parse HEAD)" = "$(git -C "$d" rev-parse origin/main)" ] \
    || echec "$nom is not in sync with origin/main" "" "git -C \"$d\" pull --ff-only (or push)"
}
exiger_propre "$CODE" "pommier"
exiger_propre "$TAP" "homebrew-pommier"

# `sort -V` compare 0.10.0 > 0.9.0 correctement, là où une comparaison de
# chaînes dirait l'inverse.
ACTUELLE=$(sed -n 's/^version = "\(.*\)"/\1/p' "$CODE/Cargo.toml" | head -1)
if [ "$VERSION" = "$ACTUELLE" ] \
   || [ "$(printf '%s\n%s\n' "$ACTUELLE" "$VERSION" | sort -V | tail -1)" != "$VERSION" ]; then
  echec "Version $VERSION is not above $ACTUELLE" "" "pick a higher one"
fi
git -C "$CODE" rev-parse -q --verify "refs/tags/$TAG" >/dev/null \
  && echec "Tag $TAG already exists" "" "pick a higher version"
grep -q '^## Unreleased$' "$CODE/CHANGELOG.md" \
  || echec "CHANGELOG.md has no '## Unreleased' section" "the release notes come from it" \
     "write what changed under '## Unreleased', commit, run again"

printf '\n  %spommier %s → %s%s\n\n' "$gras" "$ACTUELLE" "$VERSION" "$fin"

if [ "$ESSAI" = 1 ]; then
  etape "would set version = \"$VERSION\" in Cargo.toml and Cargo.lock"
  etape "would rename '## Unreleased' to '## $VERSION — $AUJOURDHUI' in CHANGELOG.md"
  etape "would run fmt --check, clippy -D warnings, cargo test"
  etape "would commit, tag $TAG (signed), push main + $TAG to gloiiire/pommier"
  etape "would wait for the Release workflow (3 binaries + checksums)"
  etape "would point Formula/pommier.rb at the $TAG binaries (3 checksums), commit, push gloiiire/homebrew-pommier"
  etape "would copy it to packaging/pommier.rb, commit, push gloiiire/pommier"
  etape "would run brew update && brew upgrade pommier, then check pommier --version"
  printf '\n  dry run — nothing was changed\n'
  exit 0
fi

# ── 1. Le code ───────────────────────────────────────────────────────────
cd "$CODE"
sed -i '' "s/^version = \"$ACTUELLE\"/version = \"$VERSION\"/" Cargo.toml
# Met à jour la ligne de `pommier` dans Cargo.lock, et rien d'autre.
cargo update --workspace --offline -q
sed -i '' "s/^## Unreleased\$/## $VERSION — $AUJOURDHUI/" CHANGELOG.md

# Rien n'est encore commité : un refus rend l'arbre tel qu'on l'a trouvé.
annuler() { git checkout -- Cargo.toml Cargo.lock CHANGELOG.md; echec "$@"; }

etape "fmt, clippy -D warnings, cargo test"
cargo fmt --check || annuler "cargo fmt refused the code" "run cargo fmt"
cargo clippy --quiet --all-targets -- -D warnings || annuler "clippy refused the code" "see the warnings above"
cargo test --quiet >/dev/null 2>&1 || annuler "cargo test failed" "run cargo test to see why"
# Le target/ d'une vérification n'a rien à faire sur le SSD.
cargo clean -q
fait "fmt, clippy, cargo test"

git commit -q -S -am "Publier $TAG"
git tag -s "$TAG" -m "pommier $TAG"
git push -q origin main "$TAG"
REVISION=$(git rev-parse "$TAG^{commit}")
fait "gloiiire/pommier  $TAG  ${REVISION:0:12}"

# ── 2. La release ────────────────────────────────────────────────────────
# Les CI téléchargent ses binaires : la formule n'est mise à jour qu'une fois
# la release faite, pour qu'une version annoncée soit une version complète.
etape "waiting for the Release workflow"
RUN=""
for _ in $(seq 1 30); do
  RUN=$(gh run list --repo gloiiire/pommier --workflow release.yml --branch "$TAG" \
        --json databaseId -q '.[0].databaseId' 2>/dev/null || true)
  [ -n "$RUN" ] && break
  sleep 2
done
[ -n "$RUN" ] || echec "The Release workflow did not start" "no run for $TAG after 60 s" \
  "gh run list --repo gloiiire/pommier --workflow release.yml"
gh run watch "$RUN" --repo gloiiire/pommier --exit-status >/dev/null \
  || echec "The Release workflow failed" "the tag $TAG is pushed, the release is not complete" \
     "gh run view $RUN --repo gloiiire/pommier --log-failed"
fait "release $TAG — 3 binaries with checksums"

# ── 3. La formule ────────────────────────────────────────────────────────
# Elle installe les binaires de la release : la version dans chaque URL, et
# l'empreinte de chaque archive, lue dans le `.sha256` que la release publie.
EMPREINTES=$(mktemp -d)
gh release download "$TAG" --repo gloiiire/pommier --pattern '*.sha256' --dir "$EMPREINTES" \
  || echec "Could not download the $TAG checksums" "" "gh release view $TAG --repo gloiiire/pommier"
cd "$TAP"
sed -i '' "s/${ACTUELLE//./\\.}/$VERSION/g" Formula/pommier.rb
for cible in aarch64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
  archive="pommier-$VERSION-$cible.tar.gz"
  empreinte=$(awk '{print $1}' "$EMPREINTES/$archive.sha256")
  [[ "$empreinte" =~ ^[0-9a-f]{64}$ ]] || echec "No checksum for $archive" "" "gh release view $TAG --repo gloiiire/pommier"
  # La ligne `sha256` qui suit l'URL de cette archive, et elle seule.
  ARCHIVE="$archive" EMPREINTE="$empreinte" perl -0pi -e \
    's/(\Q$ENV{ARCHIVE}\E"\n\s*sha256 ")[0-9a-f]{64}/${1}$ENV{EMPREINTE}/' Formula/pommier.rb
  grep -q "$empreinte" Formula/pommier.rb \
    || echec "Formula/pommier.rb was not updated for $cible" "the url/sha256 pair has an unexpected shape" \
       "edit it by hand, then commit and push homebrew-pommier"
done
grep -q "version \"$VERSION\"" Formula/pommier.rb \
  || echec "Formula/pommier.rb still names another version" "" "edit it by hand"
ruby -c Formula/pommier.rb >/dev/null
git commit -q -S -am "pommier $TAG"
git push -q origin main
fait "gloiiire/homebrew-pommier  Formula/pommier.rb → $TAG"

# La copie du dépôt de code suit le tap. Elle ne peut pas entrer dans le
# commit tagué : les empreintes n'existent qu'une fois la release construite.
# Recopiée à la main jusqu'à la 1.0.5, elle était restée en 1.0.5 après la 1.1.0.
cp Formula/pommier.rb "$CODE/packaging/pommier.rb"
cd "$CODE"
git commit -q -S -m "Porter la formule a $TAG" -- packaging/pommier.rb
git push -q origin main
fait "gloiiire/pommier  packaging/pommier.rb → $TAG"

# ── 4. Sur cette machine ─────────────────────────────────────────────────
etape "brew update && brew upgrade pommier"
brew update -q >/dev/null 2>&1 || true
# Sa sortie n'est montrée qu'en cas d'échec : `brew` y avertit sur tous les
# taps de la machine, un bruit qui ne concerne pas pommier.
if ! SORTIE_BREW=$( (brew upgrade gloiiire/pommier/pommier || brew install gloiiire/pommier/pommier) 2>&1); then
  printf '%s\n' "$SORTIE_BREW" >&2
  echec "brew upgrade failed" "see brew's output above" "brew upgrade gloiiire/pommier/pommier"
fi
INSTALLEE=$(pommier --version | awk '{print $2}')
[ "$INSTALLEE" = "$VERSION" ] \
  || echec "pommier --version says $INSTALLEE, not $VERSION" "brew did not pick up the new formula" \
     "brew update && brew upgrade gloiiire/pommier/pommier"
fait "pommier $VERSION installed"
printf '\n  published %s\n' "$TAG"
# Épingler par commit : un tag se déplace, la 1.0.5 l'a été.
printf '  CI       : uses: gloiiire/pommier@%s # %s   with: version: %s\n' \
  "$(git rev-parse "$TAG^{commit}")" "$TAG" "$VERSION"
