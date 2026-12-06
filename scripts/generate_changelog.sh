#!/usr/bin/env bash
# Generate or extract Keep-a-Changelog sections for ProjectArca/arca.
# Usage:
#   ./scripts/generate_changelog.sh --preview [range]
#   ./scripts/generate_changelog.sh --prepare <version>
#   ./scripts/generate_changelog.sh --notes <tag|version>

set -euo pipefail

CHANGELOG_FILE="CHANGELOG.md"

last_tag_before_head() {
    git describe --tags --abbrev=0 HEAD 2>/dev/null || true
}

prev_tag_before_ref() {
    local ref="$1"
    git describe --tags --abbrev=0 "${ref}^" 2>/dev/null || true
}

render_git_sections() {
    local range="$1"
    local added="" perf="" fixed="" ci="" other=""

    while IFS= read -r line; do
        [ -z "$line" ] && continue
        local hash="${line%% *}"
        local msg="${line#* }"

        case "$msg" in
            chore\(release\):*) continue ;;
        esac

        local re_feat='^feat(\([^)]+\))?:[[:space:]]*(.*)$'
        local re_perf='^perf(\([^)]+\))?:[[:space:]]*(.*)$'
        local re_fix='^fix(\([^)]+\))?:[[:space:]]*(.*)$'
        local re_ci='^(ci|build)(\([^)]+\))?:[[:space:]]*(.*)$'

        if [[ "$msg" =~ $re_feat ]]; then
            added+="- ${BASH_REMATCH[2]} (${hash})"$'\n'
        elif [[ "$msg" =~ $re_perf ]]; then
            perf+="- ${BASH_REMATCH[2]} (${hash})"$'\n'
        elif [[ "$msg" =~ $re_fix ]]; then
            fixed+="- ${BASH_REMATCH[2]} (${hash})"$'\n'
        elif [[ "$msg" =~ $re_ci ]]; then
            ci+="- ${BASH_REMATCH[3]} (${hash})"$'\n'
        else
            other+="- ${msg} (${hash})"$'\n'
        fi
    done < <(git log --no-merges --pretty=format:'%h %s' "$range")

    local emitted=0
    if [ -n "$added" ]; then
        echo "### Added"
        printf '%s' "$added"
        emitted=1
    fi
    if [ -n "$perf" ]; then
        [ "$emitted" = 1 ] && echo ""
        echo "### Performance"
        printf '%s' "$perf"
        emitted=1
    fi
    if [ -n "$fixed" ]; then
        [ "$emitted" = 1 ] && echo ""
        echo "### Fixed"
        printf '%s' "$fixed"
        emitted=1
    fi
    if [ -n "$ci" ]; then
        [ "$emitted" = 1 ] && echo ""
        echo "### CI & Build"
        printf '%s' "$ci"
        emitted=1
    fi
    if [ -n "$other" ]; then
        [ "$emitted" = 1 ] && echo ""
        echo "### Other"
        printf '%s' "$other"
        emitted=1
    fi
    if [ "$emitted" = 0 ]; then
        echo "### Changed"
        echo "- Maintenance and release preparation updates."
    fi
}

extract_section_body() {
    local heading="$1"
    awk -v target="## [${heading}]" '
        BEGIN { capture = 0 }
        {
            if ($0 == target || index($0, target " ") == 1) {
                capture = 1
                next
            }
            if (capture && /^## \[/) {
                exit
            }
            if (capture) {
                print
            }
        }
    ' "$CHANGELOG_FILE"
}

trim_blank_edges() {
    awk '
        { lines[NR] = $0 }
        END {
            start = 1
            while (start <= NR && lines[start] ~ /^[[:space:]]*$/) start++
            end = NR
            while (end >= start && lines[end] ~ /^[[:space:]]*$/) end--
            for (i = start; i <= end; i++) print lines[i]
        }
    '
}

MODE="${1:---preview}"

case "$MODE" in
    --preview)
        RANGE="${2:-}"
        if [ -z "$RANGE" ]; then
            PREV="$(last_tag_before_head)"
            if [ -n "$PREV" ]; then
                RANGE="${PREV}..HEAD"
            else
                RANGE="HEAD"
            fi
        fi
        render_git_sections "$RANGE"
        ;;

    --prepare)
        RAW_VER="${2:-}"
        VER="${RAW_VER#v}"
        if [ -z "$VER" ]; then
            echo "Usage: $0 --prepare <version>" >&2
            exit 1
        fi
        if [ ! -f "$CHANGELOG_FILE" ]; then
            cat > "$CHANGELOG_FILE" <<'EOF'
# Changelog

## [Unreleased]
EOF
        fi
        if grep -qE "^## \[${VER}\]([[:space:]]|$)" "$CHANGELOG_FILE"; then
            echo "CHANGELOG.md already contains section [$VER]; keeping curated notes."
            exit 0
        fi

        TODAY="$(date -u +%Y-%m-%d)"
        UNRELEASED_BODY="$(extract_section_body "Unreleased" | trim_blank_edges)"
        if [ -n "$UNRELEASED_BODY" ]; then
            TMP_OUT="$(mktemp)"
            awk -v ver="$VER" -v dt="$TODAY" '
                /^## \[Unreleased\]/ {
                    print "## [Unreleased]"
                    print ""
                    print "## [" ver "] - " dt
                    next
                }
                { print }
            ' "$CHANGELOG_FILE" > "$TMP_OUT"
            mv "$TMP_OUT" "$CHANGELOG_FILE"
        else
            PREV="$(last_tag_before_head)"
            RANGE="${PREV:+${PREV}..}HEAD"
            BODY_FILE="$(mktemp)"
            render_git_sections "$RANGE" > "$BODY_FILE"
            TMP_OUT="$(mktemp)"
            awk -v ver="$VER" -v dt="$TODAY" -v bfile="$BODY_FILE" '
                /^## \[Unreleased\]/ {
                    print "## [Unreleased]"
                    print ""
                    print "## [" ver "] - " dt
                    print ""
                    while ((getline line < bfile) > 0) print line
                    close(bfile)
                    next
                }
                { print }
            ' "$CHANGELOG_FILE" > "$TMP_OUT"
            rm -f "$BODY_FILE"
            mv "$TMP_OUT" "$CHANGELOG_FILE"
        fi
        echo "Updated $CHANGELOG_FILE with release [$VER] ($TODAY)"
        ;;

    --notes)
        RAW_TAG="${2:-}"
        VER="${RAW_TAG#v}"
        if [ -z "$VER" ]; then
            echo "Usage: $0 --notes <tag|version>" >&2
            exit 1
        fi

        NOTES=""
        if [ -f "$CHANGELOG_FILE" ]; then
            NOTES="$(extract_section_body "$VER" | trim_blank_edges)"
        fi
        if [ -z "$NOTES" ]; then
            TAG_REF="v${VER}"
            if git rev-parse "$TAG_REF" >/dev/null 2>&1; then
                PREV="$(prev_tag_before_ref "$TAG_REF")"
                RANGE="${PREV:+${PREV}..}${TAG_REF}"
            else
                PREV="$(last_tag_before_head)"
                RANGE="${PREV:+${PREV}..}HEAD"
            fi
            NOTES="$(render_git_sections "$RANGE")"
        fi

        echo "## Arca v${VER}"
        echo ""
        printf '%s\n' "$NOTES"
        echo ""
        echo "### Installation"
        echo '```bash'
        echo "curl -fsSL https://raw.githubusercontent.com/ProjectArca/arca/main/scripts/install.sh | bash"
        echo '```'
        echo ""
        echo "### Artifacts Verification"
        echo '```bash'
        echo "sha256sum -c SHA256SUMS.txt"
        echo '```'
        PREV_FOR_COMPARE=""
        if git rev-parse "v${VER}" >/dev/null 2>&1; then
            PREV_FOR_COMPARE="$(prev_tag_before_ref "v${VER}")"
        fi
        if [ -n "$PREV_FOR_COMPARE" ]; then
            echo ""
            echo "**Full Changelog:** https://github.com/ProjectArca/arca/compare/${PREV_FOR_COMPARE}...v${VER}"
        fi
        ;;

    *)
        echo "Usage: $0 [--preview [range] | --prepare <version> | --notes <tag>]" >&2
        exit 1
        ;;
esac
