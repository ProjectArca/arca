#!/usr/bin/env bash
# Local release & tagging helper for ProjectArca/arca.
# Usage:
#   ./scripts/release.sh <patch|minor|major|calver|X.Y.Z> [--push] [--dry-run] [--skip-tests]

set -euo pipefail

usage() {
    cat <<EOF
Usage: ./scripts/release.sh <mode|version> [options]

  <mode|version>   patch | minor | major | calver | explicit version (e.g. 0.2027.01 or v0.2027.01)
  --push           Push release commit and tag to origin (triggers GitHub Release workflow)
  --dry-run        Print actions and exit without modifying git history
  --skip-tests     Skip cargo test verification before tagging (not recommended)
EOF
}

if [ $# -lt 1 ] || [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
    usage
    exit 0
fi

TARGET="$1"
shift

PUSH=false
DRY_RUN=false
SKIP_TESTS=false

for arg in "$@"; do
    case "$arg" in
        --push) PUSH=true ;;
        --dry-run) DRY_RUN=true ;;
        --skip-tests) SKIP_TESTS=true ;;
        *)
            echo "Unknown option: $arg" >&2
            usage
            exit 1
            ;;
    esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(dirname "$SCRIPT_DIR")"
cd "$REPO_ROOT"

if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo "Error: working tree has uncommitted changes. Commit or stash before releasing." >&2
    exit 1
fi

BRANCH="$(git rev-parse --abbrev-ref HEAD)"
if [ "$BRANCH" != "main" ]; then
    echo "Warning: current branch is '$BRANCH' (expected 'main')." >&2
fi

chmod +x scripts/bump_version.sh

if [ "$TARGET" = "patch" ] || [ "$TARGET" = "minor" ] || [ "$TARGET" = "major" ] || [ "$TARGET" = "calver" ]; then
    if [ "$DRY_RUN" = true ]; then
        echo "[dry-run] Would bump version with mode '$TARGET'"
        exit 0
    fi
    ./scripts/bump_version.sh "$TARGET"
else
    VER="${TARGET#v}"
    if [ "$DRY_RUN" = true ]; then
        echo "[dry-run] Would set version to '$VER' and tag 'v$VER'"
        exit 0
    fi
    ./scripts/bump_version.sh --set "$VER"
fi

NEW_VERSION="$(./scripts/bump_version.sh get)"
TAG="v${NEW_VERSION}"

if git rev-parse "$TAG" >/dev/null 2>&1; then
    echo "Error: git tag '$TAG' already exists." >&2
    exit 1
fi

if [ "$SKIP_TESTS" = false ]; then
    echo "Running compiler verification before creating tag $TAG..."
    cargo test --workspace
    cargo test -p arca-air-eval
fi

chmod +x scripts/generate_changelog.sh
./scripts/generate_changelog.sh --prepare "$NEW_VERSION"

git add crates/arca-cli/src/toolchain.rs scripts/install.sh CHANGELOG.md
if ! git diff --cached --quiet; then
    git commit -m "chore(release): prepare ${TAG}"
fi

git tag -a "$TAG" -m "Arca ${TAG}"
echo "Created annotated tag $TAG on $(git rev-parse --short HEAD)."

if [ "$PUSH" = true ]; then
    echo "Pushing branch $BRANCH and tag $TAG to origin..."
    git push origin "$BRANCH"
    git push origin "$TAG"
    echo "Tag pushed. Watch GitHub Actions 'Release Arca' workflow at:"
    echo "  https://github.com/ProjectArca/arca/actions"
else
    echo "Next step to publish release:"
    echo "  git push origin $BRANCH && git push origin $TAG"
fi
