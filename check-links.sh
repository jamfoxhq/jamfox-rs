#!/bin/sh
# Checks that this SDK's documentation and comments point only at what a reader of the SDK can
# open: a relative link resolves to a file inside the SDK's own directory, a URL into jamfoxhq's
# repositories names one of the SDKs' own, and no line cites an issue by a bare `#123`, which
# would name an issue of whichever repository it is read in. Run from anywhere; exits 1 naming
# every line that fails.
set -eu
cd "$(dirname "$0")"
root=$(pwd -P)
failed=0

files=$(find . \( -name node_modules -o -name target -o -name .jamfox -o -name .git \) -prune -o \
  -type f \( -name '*.md' -o -name '*.rs' -o -name '*.js' -o -name '*.ts' -o -name '*.toml' \) -print)

for file in $files; do
  dir=$(dirname "$file")
  # Relative links, `](path)` or `](path#anchor)`, leaving out URLs, anchors alone and rustdoc's
  # links to items (`crate::Ctx`, `Self::send`).
  bad=$(grep -noE '\]\([^)[:space:]]+\)' "$file" | while IFS= read -r hit; do
    line=${hit%%:*}
    target=${hit#*:](}
    target=${target%)}
    target=${target%%#*}
    case $target in
      '' | http://* | https://* | mailto:* | *::*) continue ;;
    esac
    case $target in
      [A-Za-z_]*) case $target in *.* | */*) ;; *) continue ;; esac ;;
    esac
    resolved=$(realpath -m "$dir/$target")
    case $resolved in
      "$root" | "$root"/*)
        [ -e "$resolved" ] || printf '%s:%s links %s, which is not there\n' "$file" "$line" "$target"
        ;;
      *) printf '%s:%s links %s, outside the SDK\n' "$file" "$line" "$target" ;;
    esac
  done)
  if [ -n "$bad" ]; then
    printf '%s\n' "$bad" >&2
    failed=1
  fi

  if grep -nE 'github\.com/jamfoxhq/jamfox([^-a-z]|$)' "$file" >/dev/null; then
    grep -nE 'github\.com/jamfoxhq/jamfox([^-a-z]|$)' "$file" | while IFS= read -r hit; do
      printf '%s:%s names jamfoxhq/jamfox, which a reader of the SDK cannot open\n' "$file" "${hit%%:*}" >&2
    done
    failed=1
  fi

  if grep -nE '(^|[[:space:](])#[0-9]+([^0-9A-Za-z]|$)' "$file" >/dev/null; then
    grep -nE '(^|[[:space:](])#[0-9]+([^0-9A-Za-z]|$)' "$file" | while IFS= read -r hit; do
      printf '%s:%s cites an issue by number, which names one of whatever repository it is read in\n' "$file" "${hit%%:*}" >&2
    done
    failed=1
  fi
done

exit $failed
