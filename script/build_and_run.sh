#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

mode=run
case "${1:-}" in
  --verify|--debug|--logs|--build-only) mode="$1"; shift ;;
  --) shift ;;
esac
if [[ $# -gt 1 ]]; then
  echo "Usage: $0 [--verify|--debug|--logs|--build-only] [book.epub|book.fb2|book.fb2.zip|book.md|book.txt|book.djvu|book.pdf]" >&2
  exit 2
fi

profile="${BOOK_READER_PROFILE:-release}"
case "$profile" in
  release) build_folder=release ;;
  dev) build_folder=debug ;;
  *) echo "Use BOOK_READER_PROFILE=release or dev." >&2; exit 2 ;;
esac

cargo build --locked --target-dir "$root/target" --profile "$profile"
dist="$root/dist/Book Reader.app"
install_dir="${BOOK_READER_INSTALL_DIR:-$HOME/Applications}"
app="$install_dir/Book Reader.app"
if [[ -e "$app" || -L "$app" ]]; then
  if [[ -L "$app" ]] || [[ "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist" 2>/dev/null)" != local.book-reader ]]; then
    echo "The install path already contains a different app: $app" >&2
    exit 1
  fi
fi

package="$(mktemp -d "$root/target/book-reader-package.XXXXXX")"
trap 'rm -rf "$package"' EXIT
cat > "$package/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "https://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>book-reader</string>
  <key>CFBundleIdentifier</key>
  <string>local.book-reader</string>
  <key>CFBundleName</key>
  <string>Book Reader</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
PLIST

replace_file() {
  local source="$1" destination="$2" staged
  staged="$(mktemp "${destination}.XXXXXX")"
  if ! cp -p "$source" "$staged" || ! mv -f "$staged" "$destination"; then
    rm -f "$staged"
    return 1
  fi
}

for bundle in "$dist" "$app"; do
  mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
  replace_file "$root/target/$build_folder/book-reader" "$bundle/Contents/MacOS/book-reader"
  replace_file "$root/assets/AppIcon.icns" "$bundle/Contents/Resources/AppIcon.icns"
  replace_file "$package/Info.plist" "$bundle/Contents/Info.plist"
done

case "$mode" in
  --build-only) printf '%s\n' "$app" ;;
  --debug) exec lldb -- "$app/Contents/MacOS/book-reader" "$@" ;;
  *)
    if [[ $# -eq 1 ]]; then
      case "$1" in
        /*) book="$1" ;;
        *) book="$root/$1" ;;
      esac
      /usr/bin/open -n "$app" --args "$book"
    else
      /usr/bin/open -n "$app"
    fi
    case "$mode" in
      --verify) sleep 1; pgrep -x book-reader ;;
      --logs) exec /usr/bin/log stream --style compact --predicate 'process == "book-reader"' ;;
    esac
    ;;
esac
