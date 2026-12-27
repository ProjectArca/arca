#!/usr/bin/env bash
# Version reader & bump script for Arca (macOS & Linux compatible).
# Usage:
#   ./scripts/bump_version.sh get
#   ./scripts/bump_version.sh [patch|minor|major|calver]
#   ./scripts/bump_version.sh --set 0.2027.01

set -euo pipefail

VERSION_FILE="crates/arca-cli/src/toolchain.rs"
CARGO_TOML="Cargo.toml"
INSTALL_SCRIPT="scripts/install.sh"

get_version() {
    grep -E 'pub const ARCA_VERSION' "$VERSION_FILE" | sed -E 's/.*"([^"]+)".*/\1/' | head -1
}

sed_inplace() {
    local expr="$1"
    local file="$2"
    if [ "$(uname -s)" = "Darwin" ]; then
        sed -i '' -E "$expr" "$file"
    else
        sed -i -E "$expr" "$file"
    fi
}

if [ "${1:-}" = "get" ] || [ "${1:-}" = "--current" ]; then
    get_version
    exit 0
fi

CURRENT="$(get_version)"
NEW_VERSION=""

if [ "${1:-}" = "--set" ]; then
    RAW="${2:-}"
    RAW="${RAW#v}"
    if [[ ! "$RAW" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
        echo "Error: invalid version '$RAW'. Expected X.Y.Z or X.Y.Z-prerelease" >&2
        exit 1
    fi
    NEW_VERSION="$RAW"
else
    PART="${1:-patch}"
    BASE_VER="${CURRENT%%-*}"
    IFS='.' read -r major minor patch <<< "$BASE_VER"
    major=$((10#$major))
    minor=$((10#$minor))
    patch=$((10#$patch))

    case "$PART" in
        patch)
            patch=$((patch + 1))
            NEW_VERSION="${major}.${minor}.${patch}"
            ;;
        minor)
            minor=$((minor + 1))
            NEW_VERSION="${major}.${minor}.0"
            ;;
        major)
            major=$((major + 1))
            NEW_VERSION="${major}.0.0"
            ;;
        calver)
            YEAR="$(date +%Y)"
            MONTH="$(date +%m)"
            if [ "$minor" = "$YEAR" ] && [ "$((10#$patch))" -ge "$((10#$MONTH))" ]; then
                NEW_VERSION="0.${YEAR}.$((patch + 1))"
            else
                NEW_VERSION="0.${YEAR}.${MONTH}"
            fi
            ;;
        *)
            echo "Usage: $0 [get|patch|minor|major|calver|--set <version>]" >&2
            exit 1
            ;;
    esac
fi

echo "Current version: $CURRENT"
echo "New version:     $NEW_VERSION"

sed_inplace "s/(pub const ARCA_VERSION: &str = )\"[^\"]+\";/\1\"${NEW_VERSION}\";/" "$VERSION_FILE"
sed_inplace "s/^version = \"[^\"]+\"/version = \"${NEW_VERSION}\"/" "$CARGO_TOML"
sed_inplace "s/^ARCA_VERSION=\"[^\"]+\"/ARCA_VERSION=\"${NEW_VERSION}\"/" "$INSTALL_SCRIPT"

echo "Updated $VERSION_FILE, $CARGO_TOML, and $INSTALL_SCRIPT to $NEW_VERSION"
