#!/usr/bin/env sh
# The three shells agree on their colour tokens, and the map's route colour
# agrees with theirs.
#
#   scripts/theme-parity.sh [--strict-map-route]
#
# Reads the opaque colour tokens of:
#
#   apps/ios/StaNavi/UI/Tokens.swift                           `SnColor`, `Color(hex: 0xRRGGBB)`
#   apps/android/app/src/main/kotlin/dev/kanizu/nav/ui/Tokens.kt `SnColor`, `Color(0xFFRRGGBB)`
#   apps/web/src/styles/tokens.css                             first `:root`, `--sn-color-*: #rrggbb`
#   crates/knz-scene/src/theme.rs                              `Theme::STA_NAVI`, `Srgb(0xrrggbb)`
#
# A token's name is compared lower-cased with `-` and `_` removed, so
# `brandInk`, `brand_ink` and `--sn-color-brand-ink` are one token.
# Translucent tokens (an alpha channel, or `rgb(... / a)`) are not compared.
#
# Fails when:
#   - a token two or more shells define has different values in them;
#   - one of the core tokens (route, brand, ok, danger) is missing from a shell;
#   - with --strict-map-route: the map's `Theme::route` differs from the
#     shells' `route`. Without the flag the mismatch is reported and passes.
#
# The map's destination and origin pucks are compared with the shells'
# `dest` and `stepfree` too; those differences are reported, never fatal.
set -eu

cd "$(dirname "$0")/.."

strict_route=0
for arg in "$@"; do
    case "$arg" in
        --strict-map-route) strict_route=1 ;;
        -h | --help)
            sed -n '2,26p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "theme-parity: unknown argument: $arg" >&2
            exit 2
            ;;
    esac
done

swift=apps/ios/StaNavi/UI/Tokens.swift
kotlin=apps/android/app/src/main/kotlin/dev/kanizu/nav/ui/Tokens.kt
css=apps/web/src/styles/tokens.css
theme=crates/knz-scene/src/theme.rs
for file in "$swift" "$kotlin" "$css" "$theme"; do
    [ -f "$file" ] || { echo "theme-parity: missing $file" >&2; exit 2; }
done

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

# Each extractor prints `name #rrggbb`, name normalised, hex lower-case,
# first definition wins. A token counts only at the start of its line (after
# indentation), so one commented out with `//` or `/*` never wins.
norm='function norm(s) { s = tolower(s); gsub(/[-_]/, "", s); return s }
      function emit(n, h) { n = norm(n); h = tolower(h); if (!(n in seen)) { seen[n] = 1; print n, "#" h } }'

awk "$norm"'
    /^enum SnColor[[:space:]]*\{/ { inside = 1; next }
    inside && /^\}/ { inside = 0 }
    inside && match($0, /^[[:space:]]*static let [A-Za-z0-9_]+ = Color\(hex: 0x[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f](, alpha: 0x[0-9A-Fa-f][0-9A-Fa-f])?\)/) {
        line = substr($0, RSTART, RLENGTH)
        sub(/^[[:space:]]+/, "", line)
        split(line, words, " ")
        hex = line; sub(/.*hex: 0x/, "", hex); hex = substr(hex, 1, 6)
        alpha = "ff"; if (line ~ /alpha:/) { alpha = line; sub(/.*alpha: 0x/, "", alpha); alpha = tolower(substr(alpha, 1, 2)) }
        if (alpha == "ff") emit(words[3], hex)
    }' "$swift" >"$scratch/swift"

awk "$norm"'
    /^object SnColor[[:space:]]*\{/ { inside = 1; next }
    inside && /^\}/ { inside = 0 }
    inside && match($0, /^[[:space:]]*val [A-Za-z0-9_]+ = Color\(0x[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]\)/) {
        line = substr($0, RSTART, RLENGTH)
        sub(/^[[:space:]]+/, "", line)
        split(line, words, " ")
        argb = line; sub(/.*Color\(0x/, "", argb); argb = substr(argb, 1, 8)
        if (tolower(substr(argb, 1, 2)) == "ff") emit(words[2], substr(argb, 3, 6))
    }' "$kotlin" >"$scratch/kotlin"

awk "$norm"'
    !done && /^:root[[:space:]]*\{/ { inside = 1; next }
    inside && /^\}/ { inside = 0; done = 1 }
    inside && match($0, /^[[:space:]]*--sn-color-[a-z0-9-]+:[[:space:]]*#[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f];/) {
        line = substr($0, RSTART, RLENGTH)
        sub(/^[[:space:]]+/, "", line)
        name = line; sub(/^--sn-color-/, "", name); sub(/:.*/, "", name)
        hex = line; sub(/.*#/, "", hex); hex = substr(hex, 1, 6)
        emit(name, hex)
    }' "$css" >"$scratch/css"

awk "$norm"'
    /pub const STA_NAVI: Self = Self \{/ { inside = 1; next }
    inside && /^[[:space:]]*\};/ { inside = 0 }
    inside && match($0, /^[[:space:]]*[a-z_]+: Srgb\(0x[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]\)/) {
        line = substr($0, RSTART, RLENGTH)
        sub(/^[[:space:]]+/, "", line)
        name = line; sub(/:.*/, "", name)
        hex = line; sub(/.*0x/, "", hex); hex = substr(hex, 1, 6)
        emit(name, hex)
    }' "$theme" >"$scratch/theme"

for shell in swift kotlin css theme; do
    [ -s "$scratch/$shell" ] || { echo "theme-parity: no colour tokens read from the $shell file: has its layout changed?" >&2; exit 2; }
done

# value <file> <name>: the token's hex, or empty.
value() { awk -v n="$2" '$1 == n { print $2; exit }' "$scratch/$1"; }

failures=0
fail() { echo "FAIL  $*"; failures=$((failures + 1)); }

echo "Shell tokens (opaque): iOS $(wc -l <"$scratch/swift"), Android $(wc -l <"$scratch/kotlin"), Web $(wc -l <"$scratch/css")"
printf '%-16s %-9s %-9s %-9s %s\n' token iOS Android Web parity
cat "$scratch/swift" "$scratch/kotlin" "$scratch/css" | awk '{ print $1 }' | sort | uniq -c | awk '$1 >= 2 { print $2 }' >"$scratch/shared"
while read -r name; do
    s=$(value swift "$name"); k=$(value kotlin "$name"); c=$(value css "$name")
    distinct=$(printf '%s\n%s\n%s\n' "$s" "$k" "$c" | sed '/^$/d' | sort -u | wc -l)
    verdict=ok
    [ "$distinct" -le 1 ] || verdict=MISMATCH
    printf '%-16s %-9s %-9s %-9s %s\n' "$name" "${s:--}" "${k:--}" "${c:--}" "$verdict"
    [ "$verdict" = ok ] || fail "shell token '$name' differs: iOS ${s:--}, Android ${k:--}, Web ${c:--}"
done <"$scratch/shared"

for name in route brand ok danger; do
    for shell in swift kotlin css; do
        [ -n "$(value "$shell" "$name")" ] || fail "core token '$name' is missing from the $shell tokens"
    done
done

echo
echo "Map theme (Theme::STA_NAVI) against the shells:"
# map token, shell token, fatal under --strict-map-route
for pair in route:route:1 routedestination:dest:0 routeorigin:stepfree:0; do
    map_name=${pair%%:*}; rest=${pair#*:}; shell_name=${rest%%:*}; gated=${rest#*:}
    m=$(value theme "$map_name"); w=$(value css "$shell_name")
    if [ -z "$m" ] || [ -z "$w" ]; then
        fail "map token '$map_name' (${m:-missing}) or shell token '$shell_name' (${w:-missing}) not found"
    elif [ "$m" = "$w" ]; then
        printf '  %-18s %s = shells %-9s %s\n' "$map_name" "$m" "$shell_name" ok
    elif [ "$gated" = 1 ] && [ "$strict_route" = 1 ]; then
        printf '  %-18s %s ≠ shells %-9s %s\n' "$map_name" "$m" "$shell_name" "$w"
        fail "map route $m differs from the shells' route $w (--strict-map-route)"
    else
        note=advisory
        [ "$gated" = 1 ] && note="advisory until --strict-map-route"
        printf '  %-18s %s ≠ shells %-9s %s (%s)\n' "$map_name" "$m" "$shell_name" "$w" "$note"
    fi
done

echo
if [ "$failures" -gt 0 ]; then
    echo "theme-parity: $failures failure(s)"
    exit 1
fi
echo "theme-parity: ok"
